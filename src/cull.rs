//! Culling: group similar shots into stacks, flag blurry frames and misfires,
//! and pick the best of each stack. Classical image measures, plus faces when a
//! face engine is installed ([`crate::faces`]): closed eyes and soft faces on the
//! main subjects are flagged, and a burst's pick prefers sharp faces with open eyes.
//!
//! Everything works from the camera's embedded preview at ~1024 px (faces at its
//! 1/4-scale decode, and small faces at 1/2), so a day of 40 MB RAWs is analysed in
//! seconds, and results are cached per file.

use crate::faces::{Engine, Face, FaceSet, Scene, main_faces};
use crate::media::{Item, Kind, read_meta};
use image::{GrayImage, imageops};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Measurements for one photo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Signals {
    /// Sharpness of the sharpest region (90th-percentile tile Laplacian energy).
    pub sharpness: f32,
    /// Mean luminance, 0..1.
    pub brightness: f32,
    /// Share of pixels crushed to black / blown to white.
    pub clipped_dark: f32,
    pub clipped_bright: f32,
    /// Overall detail (std-dev of luminance), low for blank frames.
    pub detail: f32,
    /// 64-bit difference hash for visual similarity.
    pub dhash: u64,
    /// Shot time with milliseconds.
    pub taken_ms: i64,
    pub exposure_bias: Option<f64>,
    /// The light the frame took in, in stops (`media::Meta::exposure`): an HDR mode steps this.
    pub exposure: Option<f64>,
    /// Width / height of the upright picture.
    pub aspect: f32,
    /// Faces, once a face engine has looked (None: not measured, e.g. no face models installed).
    pub faces: Option<FaceSet>,
    /// Whole-picture scores from the face engine where it has them (Apple Vision); None elsewhere.
    #[serde(default)]
    pub scene: Option<Scene>,
}

/// Bursts, brackets, your stacks and a tool's: the kinds `crate::stacks` finds.
pub type StackKind = crate::stacks::Kind;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stack {
    pub kind: StackKind,
    /// Indices into the analysed shot list, in time order.
    pub members: Vec<usize>,
    /// Index (into the shot list) of the suggested best frame (a bracket's or tool stack's top).
    pub best: usize,
    /// Group shots (E-A3): each person's best face, and the frames by how many people look good.
    #[serde(default)]
    pub faces: Vec<BestFace>,
    #[serde(default)]
    pub everyone: Vec<FrameFaces>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Verdict {
    pub blurry: bool,
    pub misfire: bool,
    /// A main subject is blinking.
    pub eyes_closed: bool,
    /// A main subject's face is soft although the frame is sharp elsewhere (focus missed, motion).
    pub soft_face: bool,
    /// Suggested pick (a stack's best, or a good single shot).
    pub pick: bool,
    /// 0..1 relative quality within its stack/day, for sorting.
    pub score: f32,
    pub stack: Option<usize>,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub stacks: Vec<Stack>,
    pub verdicts: Vec<Verdict>,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Max gap between consecutive frames in one stack.
    pub max_gap_ms: i64,
    /// Max dHash distance (of 64 bits) between neighbours in a stack.
    pub max_hash_distance: u32,
    /// A frame is blurry below this share of its stack's sharpest frame…
    pub blur_vs_stack: f32,
    /// …or below this share of the day's median sharpness.
    pub blur_vs_day: f32,
    /// A main face's eyes count as closed at this closure (0..1) or more.
    pub eyes_closed: f32,
    /// A main face is soft below this share of the same subject's sharpest face in its stack…
    pub face_vs_stack: f32,
    /// …or below this share of the frame's own sharpness (both at the same scale).
    pub face_vs_frame: f32,
    /// A main face's eyes are soft below this share of the sharpest part of the same head (focus on
    /// the ear, the hair or the jaw, not the eye: `Face::eye_sharpness` against `head_sharpness`, both
    /// `faces::regions`' re-blur sharpness). On a day at the beach (2026-12-06, 129 faces judged, sun,
    /// sunset and against the light) no open eye in focus measured under 0.56; eyes shut and looking
    /// down into the flare were the only ones under 0.45.
    pub eyes_vs_head: f32,
    /// In a stack, how much open eyes and a sharp main face weigh against overall sharpness.
    pub w_eyes: f32,
    pub w_face: f32,
    /// Extra burst-ranking terms from engines that have them (off where absent, ADR 0001):
    /// Apple's aesthetics score (-1..1) and the main faces' capture quality (0..1). Aesthetics
    /// tracks human quality scores better than sharpness on BID, LIVE Challenge, AADB and GFIQA-20k
    /// and as well on KonIQ-10k (Spearman 0.60–0.79 vs 0.14–0.62), and adding it at 0.15 lifts the
    /// burst score on all five (docs/research/faces.md "IQA"), so it weighs as much as the
    /// later-frame preference. Face capture quality is the weakest signal even on GFIQA-20k's face
    /// photos (0.41 vs face sharpness 0.56) and adds about a point there (under the 2-point bar),
    /// and a frame whose face isn't found would lose the term, so it stays 0.
    pub w_aesthetic: f32,
    pub w_face_quality: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            max_gap_ms: 2500,
            max_hash_distance: 18,
            blur_vs_stack: 0.40,
            blur_vs_day: 0.0,
            eyes_closed: 0.5,
            face_vs_stack: 0.33,
            face_vs_frame: 0.0,
            eyes_vs_head: 0.45,
            w_eyes: 0.3,
            w_face: 0.3,
            w_aesthetic: 0.15,
            w_face_quality: 0.0,
        }
    }
}

/// UI tests only: `SHOTSEER_TEST_CULL_DELAY_MS` slows every photo's measurement by that much, so a
/// test can act while a day is still being analysed (R9 in docs/research/ui-review-2026-11-26.md).
fn test_delay() {
    static MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let ms = *MS.get_or_init(|| std::env::var("SHOTSEER_TEST_CULL_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Measure one photo from its preview (no faces).
pub fn measure(path: &Path) -> Option<Signals> {
    measure_with(path, None)
}

/// Measure one photo, and its faces when there's a face engine.
pub fn measure_with(path: &Path, engine: Option<&Engine>) -> Option<Signals> {
    test_delay();
    // Sharpness is judged on the full-size preview: a camera's small preview hides soft focus.
    // Its 1/4-scale decode (1752 px for a Sony) is what faces are looked for in.
    let big = crate::preview::decode_at_least(path, 1024)?;
    // A face engine's request that failed even after retrying leaves the faces unmeasured (None),
    // never "no faces": the photo is then measured again on the next pass.
    let not_measured = |what: &str, e: anyhow::Error| {
        tracing::warn!("shotseer: {what} of {} not measured, will try again: {e:#}", path.display());
    };
    let mut faces = engine.and_then(|e| e.analyse(path, &big).map_err(|e| not_measured("faces", e)).ok());
    let img = crate::preview::fit(big, 1024);
    let scene = match engine.map(|e| e.scene(&img)) {
        Some(Ok(s)) => Some(s).filter(|s| *s != Scene::default()),
        Some(Err(e)) => {
            not_measured("scene scores", e);
            faces = None;
            None
        }
        None => None,
    };
    let gray: GrayImage = imageops::grayscale(&img);
    let (w, h) = gray.dimensions();
    if w < 32 || h < 32 {
        return None;
    }
    let px = gray.as_raw();
    let n = px.len() as f32;
    let mean = px.iter().map(|&v| v as f32).sum::<f32>() / n;
    let var = px.iter().map(|&v| (v as f32 - mean).powi(2)).sum::<f32>() / n;
    let clipped_dark = px.iter().filter(|&&v| v <= 3).count() as f32 / n;
    let clipped_bright = px.iter().filter(|&&v| v >= 252).count() as f32 / n;

    // Laplacian energy per tile; the sharpest region decides (subject sharp, background soft is fine).
    let tiles = 8u32;
    let (tw, th) = (w / tiles, h / tiles);
    let mut tile_energy = Vec::with_capacity((tiles * tiles) as usize);
    for ty in 0..tiles {
        for tx in 0..tiles {
            let (x0, y0) = (tx * tw + 1, ty * th + 1);
            let (x1, y1) = ((tx + 1) * tw - 1, (ty + 1) * th - 1);
            let mut sum = 0f64;
            let mut sq = 0f64;
            let mut cnt = 0f64;
            for y in y0..y1 {
                let row = (y * w) as usize;
                for x in x0..x1 {
                    let i = row + x as usize;
                    let c = px[i] as f64;
                    let lap = 4.0 * c - px[i - 1] as f64 - px[i + 1] as f64 - px[i - w as usize] as f64 - px[i + w as usize] as f64;
                    sum += lap;
                    sq += lap * lap;
                    cnt += 1.0;
                }
            }
            if cnt > 0.0 {
                let m = sum / cnt;
                tile_energy.push((sq / cnt - m * m) as f32);
            }
        }
    }
    tile_energy.sort_by(|a, b| a.total_cmp(b));
    let sharpness = tile_energy[(tile_energy.len() as f32 * 0.9) as usize].max(0.0);

    // dHash: 9x8 grey, compare neighbours.
    let small = imageops::resize(&gray, 9, 8, imageops::FilterType::Triangle);
    let mut dhash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            if small.get_pixel(x, y)[0] > small.get_pixel(x + 1, y)[0] {
                dhash |= 1 << (y * 8 + x);
            }
        }
    }
    let meta = read_meta(path);
    let taken = meta.as_ref().and_then(|m| m.taken).unwrap_or_else(|| chrono::DateTime::UNIX_EPOCH.naive_utc());
    let taken_ms = taken.and_utc().timestamp_millis() + meta.as_ref().and_then(|m| m.subsec_ms).unwrap_or(0) as i64;
    Some(Signals {
        sharpness,
        brightness: mean / 255.0,
        clipped_dark,
        clipped_bright,
        detail: var.sqrt() / 255.0,
        dhash,
        taken_ms,
        exposure_bias: meta.as_ref().and_then(|m| m.exposure_bias),
        exposure: meta.as_ref().and_then(crate::media::Meta::exposure),
        aspect: w as f32 / h as f32,
        faces,
        scene,
    })
}

/// The file to analyse for a shot: the RAW (its preview) or the JPEG.
pub fn primary(files: &[&Item]) -> Option<PathBuf> {
    files
        .iter()
        .find(|f| f.kind == Kind::Raw)
        .or_else(|| files.iter().find(|f| matches!(f.kind, Kind::Jpeg | Kind::Rendered)))
        .map(|f| f.path.clone())
}

/// Measure many photos in parallel, using `cache` (path → signals) where file size/mtime match.
/// Faces are whatever the cache already holds (see [`measure_all_with`]).
pub fn measure_all(paths: &[PathBuf], cache: &mut Cache) -> Vec<Option<Signals>> {
    measure_all_with(paths, cache, None)
}

/// Like [`measure_all`]; with an engine, photos whose cached entry lacks this engine's faces
/// (none yet, another engine's, an older version's) are measured again, faces included.
pub fn measure_all_with(paths: &[PathBuf], cache: &mut Cache, engine: Option<&Engine>) -> Vec<Option<Signals>> {
    let keys: Vec<String> = paths.iter().map(|p| cache_key(p)).collect();
    let id = engine.map(|e| e.id());
    let stale = |s: &Signals| id.as_ref().is_some_and(|id| s.faces.as_ref().is_none_or(|f| &f.engine != id));
    let todo: Vec<(usize, &PathBuf)> = paths.iter().enumerate().filter(|(i, _)| cache.entries.get(&keys[*i]).is_none_or(stale)).collect();
    let fresh: Vec<(usize, Option<Signals>)> = todo.par_iter().map(|(i, p)| (*i, measure_with(p, engine))).collect();
    for (i, s) in fresh {
        if let Some(s) = s {
            cache.entries.insert(keys[i].clone(), s);
            cache.dirty = true;
        }
    }
    keys.iter().map(|k| cache.entries.get(k).cloned()).collect()
}

/// Two frames' faces are the same subject when they sit in about the same place at about the
/// same size (frames of a burst barely move).
fn same_subject(a: &Face, b: &Face) -> bool {
    let (ax, ay) = (a.x + a.w / 2.0, a.y + a.h / 2.0);
    let (bx, by) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    let r = a.h / b.h.max(1e-6);
    ((ax - bx).powi(2) + (ay - by).powi(2)).sqrt() < a.h * 0.75 && (0.7..1.43).contains(&r)
}

fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// What a photo's main subjects look like, for flags and ranking.
#[derive(Debug, Clone, Default)]
pub struct Subjects {
    /// The main faces (see [`main_faces`]).
    pub faces: Vec<Face>,
    /// Main faces whose eyes could be judged, and how many of them are closed.
    pub judged: usize,
    pub closed: usize,
    /// The largest main face's sharpness, if it could be measured.
    pub sharpness: Option<f32>,
    /// The largest main face's eye-region sharpness and its head's sharpest region, if measured.
    pub eyes: Option<(f32, f32)>,
}

impl Subjects {
    /// How sharp the eyes are against the sharpest part of the head (1: the eyes are), if measured.
    pub fn eyes_share(&self) -> Option<f32> {
        self.eyes.filter(|(_, h)| *h > 0.0).map(|(e, h)| (e / h).min(1.0))
    }
}

/// The main subjects of a photo whose faces were measured (None: not measured).
pub fn subjects(s: &Signals, o: &Options) -> Option<Subjects> {
    let set = s.faces.as_ref()?;
    let main: Vec<Face> = main_faces(&set.faces, s.aspect).into_iter().map(|k| set.faces[k].clone()).collect();
    // Behind sunglasses neither a blink nor the eyes' focus can be seen (`faces::eyewear`).
    let judged: Vec<&Face> = main.iter().filter(|f| f.closed.is_some() && !f.eyewear).collect();
    let closed = judged.iter().filter(|f| f.closed.unwrap_or(0.0) >= o.eyes_closed).count();
    let largest = main.iter().max_by(|a, b| a.h.total_cmp(&b.h));
    let sharpness = largest.and_then(|f| f.sharpness);
    let eyes = largest.filter(|f| !f.eyewear).and_then(|f| f.eye_sharpness.zip(f.head_sharpness));
    Some(Subjects { judged: judged.len(), closed, sharpness, eyes, faces: main })
}

/// A stack to analyse (from [`groups`], or the library's own stacks: `crate::stacks`): shot indices
/// in the order shown, its kind, and the shot that stands for it when the kind has no best frame.
#[derive(Debug, Clone)]
pub struct Group {
    pub members: Vec<usize>,
    pub kind: StackKind,
    pub top: Option<usize>,
}

/// Stacks found from the pictures alone (the CLI, evaluations): consecutive frames close in time
/// that also look alike; a bracket when the exposure steps.
#[expect(clippy::unwrap_used, reason = "every index in `order` is a frame with signals (filtered where `order` is made)")]
pub fn groups(signals: &[Option<Signals>], o: &Options) -> Vec<Group> {
    let mut order: Vec<usize> = (0..signals.len()).filter(|&i| signals[i].is_some()).collect();
    order.sort_by_key(|&i| signals[i].as_ref().unwrap().taken_ms);
    let mut runs: Vec<Vec<usize>> = vec![];
    for &i in &order {
        let s = signals[i].as_ref().unwrap();
        let join = runs.last().and_then(|g| g.last()).is_some_and(|&j| {
            let p = signals[j].as_ref().unwrap();
            let bracket_step = (s.exposure_bias.is_some() && p.exposure_bias.is_some() && s.exposure_bias != p.exposure_bias)
                || s.exposure.zip(p.exposure).is_some_and(|(a, b)| (a - b).abs() >= 1.0);
            s.taken_ms - p.taken_ms <= o.max_gap_ms
                && (hamming(s.dhash, p.dhash) <= o.max_hash_distance || (bracket_step && hamming(s.dhash, p.dhash) <= 28))
        });
        match runs.last_mut() {
            Some(g) if join => g.push(i),
            _ => runs.push(vec![i]),
        }
    }
    runs.into_iter()
        .filter(|g| g.len() > 1)
        .map(|g| {
            let bracket = crate::stacks::is_bracket(g.iter().map(|&i| {
                let s = signals[i].as_ref().unwrap();
                (s.exposure_bias, s.exposure)
            }));
            Group { kind: if bracket { StackKind::Bracket } else { StackKind::Burst }, members: g, top: None }
        })
        .collect()
}

/// Group, flag and rank. `signals` is in shot (time) order.
pub fn analyse(signals: &[Option<Signals>], o: &Options) -> Report {
    analyse_groups(signals, &groups(signals, o), o)
}

fn noun(kind: StackKind) -> &'static str {
    match kind {
        StackKind::Burst => "burst",
        StackKind::Bracket => "bracket",
        StackKind::Hdr => "HDR set",
        StackKind::Nr => "NR set",
        StackKind::Manual | StackKind::Tool => "stack",
    }
}

fn pct(a: f32, b: f32) -> u32 {
    if b > 0.0 { (100.0 * a / b).round().clamp(0.0, 100.0) as u32 } else { 0 }
}

/// Misfires (blank, black or white frames): the first rule that holds marks the frame, with its reason.
type Rule = (fn(&Signals) -> bool, fn(&Signals) -> String);
const MISFIRES: &[Rule] = &[
    (|s| s.brightness < 0.04 || s.clipped_dark > 0.85, |s| format!("almost black ({}% of the frame is black)", pct(s.clipped_dark, 1.0))),
    (|s| s.brightness > 0.96 || s.clipped_bright > 0.85, |s| format!("blown out ({}% of the frame is white)", pct(s.clipped_bright, 1.0))),
    (|s| s.detail < 0.025, |_| "no detail: an empty or covered frame".into()),
];

/// Flag and rank with the stacks given (a shot in none is on its own). Only bursts and your own
/// stacks get a best frame and "softer than the rest" (`StackKind::ranked`); a bracket or a tool's
/// stack is kept as it is (J3-04). Every call carries its reason, with the numbers behind it (E-A4).
#[expect(clippy::unwrap_used, reason = "every index in a unit is a frame with signals (filtered where the units are made)")]
pub fn analyse_groups(signals: &[Option<Signals>], groups: &[Group], o: &Options) -> Report {
    let n = signals.len();
    let mut verdicts = vec![Verdict::default(); n];
    let subj: Vec<Option<Subjects>> = signals.iter().map(|s| s.as_ref().and_then(|s| subjects(s, o))).collect();

    // Misfires: blank, black or white frames.
    for (i, s) in signals.iter().enumerate() {
        let Some(s) = s else { continue };
        if let Some((_, why)) = MISFIRES.iter().find(|(is, _)| is(s)) {
            verdicts[i].misfire = true;
            verdicts[i].reasons.push(why(s));
        }
    }

    // Units: each given stack (its measured frames), then every other measured shot on its own.
    let mut in_group = vec![false; n];
    let mut units: Vec<(Vec<usize>, StackKind, Option<usize>)> = vec![];
    for g in groups {
        let m: Vec<usize> = g.members.iter().copied().filter(|&i| i < n && signals[i].is_some() && !in_group[i]).collect();
        for &i in &m {
            in_group[i] = true;
        }
        if !m.is_empty() {
            units.push((m, g.kind, g.top.filter(|t| *t < n && signals[*t].is_some())));
        }
    }
    let mut singles: Vec<usize> = (0..n).filter(|&i| signals[i].is_some() && !in_group[i]).collect();
    singles.sort_by_key(|&i| signals[i].as_ref().unwrap().taken_ms);
    units.extend(singles.into_iter().map(|i| (vec![i], StackKind::Burst, None)));

    // Day-level sharpness reference (median of non-misfires).
    let mut sharp: Vec<f32> =
        (0..n).filter(|&i| signals[i].is_some() && !verdicts[i].misfire).map(|i| signals[i].as_ref().unwrap().sharpness).collect();
    sharp.sort_by(|a, b| a.total_cmp(b));
    let day_median = sharp.get(sharp.len() / 2).copied().unwrap_or(0.0);

    let quality = |s: &Signals| -> f32 {
        // Sharpness dominates; clipping costs.
        s.sharpness.sqrt() * (1.0 - (s.clipped_bright * 2.0).min(0.6)) * (1.0 - (s.clipped_dark * 1.5).min(0.5))
    };

    let mut stacks = vec![];
    for (g, kind, top) in &units {
        let (g, kind) = (g.as_slice(), *kind);
        let ranked = g.len() > 1 && kind.ranked();
        let what = noun(kind);
        let best_q = g.iter().filter(|&&i| !verdicts[i].misfire).map(|&i| quality(signals[i].as_ref().unwrap())).fold(0f32, f32::max);
        let max_sharp = g.iter().map(|&i| signals[i].as_ref().unwrap().sharpness).fold(0f32, f32::max);
        // The sharpest the same subject's face gets in this stack (matched by place and size).
        let same_face_best = |i: usize| -> f32 {
            let Some(f) = subj[i].as_ref().and_then(|m| m.faces.iter().max_by(|a, b| a.h.total_cmp(&b.h))) else { return 0.0 };
            g.iter()
                .filter_map(|&j| subj[j].as_ref())
                .flat_map(|m| m.faces.iter())
                .filter(|o| same_subject(f, o))
                .filter_map(|o| o.sharpness)
                .fold(0f32, f32::max)
        };
        let max_face = g.iter().filter_map(|&i| subj[i].as_ref()?.sharpness).fold(0f32, f32::max);
        for &i in g {
            let s = signals[i].as_ref().unwrap();
            let v = &mut verdicts[i];
            v.score = if best_q > 0.0 { (quality(s) / best_q).min(1.0) } else { 0.0 };
            if v.misfire {
                continue;
            }
            if ranked && s.sharpness < max_sharp * o.blur_vs_stack {
                v.blurry = true;
                v.reasons.push(format!("soft: {}% as sharp as the sharpest frame of its {what}", pct(s.sharpness, max_sharp)));
            } else if day_median > 0.0 && s.sharpness < day_median * o.blur_vs_day {
                v.blurry = true;
                v.reasons.push(format!("soft: {}% as sharp as the day's typical shot", pct(s.sharpness, day_median)));
            }
            let Some(m) = &subj[i] else { continue };
            if m.closed > 0 {
                v.eyes_closed = true;
                v.reasons.push(if m.faces.len() == 1 {
                    "eyes closed".into()
                } else {
                    format!("eyes closed ({} of {} faces)", m.closed, m.faces.len())
                });
            }
            // A soft face only matters when the frame itself isn't already flagged soft.
            if !v.blurry
                && let Some(fs) = m.sharpness
            {
                let best = same_face_best(i);
                if ranked && best > 0.0 && fs < best * o.face_vs_stack {
                    v.soft_face = true;
                    v.reasons.push(format!("focus missed the face: {}% as sharp as the same face in its {what}'s best", pct(fs, best)));
                } else if fs < s.sharpness * o.face_vs_frame {
                    v.soft_face = true;
                    v.reasons.push("focus missed the face: the frame is sharper elsewhere (behind or in front of it)".into());
                }
            }
            // The face is sharp enough, but its eyes aren't: the focus landed beside them.
            if !v.blurry
                && !v.soft_face
                && let Some(share) = m.eyes_share().filter(|e| *e < o.eyes_vs_head)
            {
                v.soft_face = true;
                v.reasons.push(format!(
                    "focus on the ear, not the eye: the eyes are {}% as sharp as the sharpest part of the head",
                    pct(share, 1.0)
                ));
            }
        }
        // Best frame: sharpest relative to the burst, with a small preference for later frames.
        // Measured on 596 bursts where you exported some frames but not others: this matches your
        // pick 45.5% of the time (sharpness alone 41.9%, random 36.8%) and never chooses a soft frame.
        // With faces, frames whose main subjects blink or whose main face is softer lose ground.
        let steps = g.len().max(2) as f32 - 1.0;
        let rank = |k: usize, i: usize| {
            let s = signals[i].as_ref().unwrap();
            let rel = if best_q > 0.0 { quality(s) / best_q } else { 0.0 };
            let mut r = rel + 0.15 * (k as f32 / steps);
            if let Some(m) = &subj[i] {
                if m.judged > 0 {
                    r -= o.w_eyes * m.closed as f32 / m.judged as f32;
                }
                if let Some(fs) = m.sharpness.filter(|_| max_face > 0.0) {
                    r -= o.w_face * (1.0 - (fs / max_face).sqrt());
                }
                if let Some(e) = m.eyes_share().filter(|e| *e < o.eyes_vs_head) {
                    r -= o.w_face * (1.0 - e);
                }
                let q: Vec<f32> = m.faces.iter().filter_map(|f| f.quality).collect();
                if !q.is_empty() {
                    r += o.w_face_quality * q.iter().sum::<f32>() / q.len() as f32;
                }
            }
            if let Some(a) = s.scene.as_ref().and_then(|c| c.aesthetic) {
                r += o.w_aesthetic * a;
            }
            r
        };
        let best = if ranked || g.len() == 1 {
            g.iter()
                .enumerate()
                .filter(|(_, i)| !verdicts[**i].misfire)
                .max_by(|(ka, a), (kb, b)| rank(*ka, **a).total_cmp(&rank(*kb, **b)))
                .map(|(_, i)| *i)
                .unwrap_or(g[0])
        } else {
            top.unwrap_or(g[0])
        };
        let good = |v: &Verdict| !v.misfire && !v.blurry && !v.eyes_closed && !v.soft_face;
        verdicts[best].pick = good(&verdicts[best]);
        if ranked {
            // Why this frame (E-A4): what it has that the others lack.
            let blinks = g.iter().filter(|&&j| j != best && verdicts[j].eyes_closed).count();
            let mut why = vec![];
            if !verdicts[best].eyes_closed && blinks > 0 {
                why.push(format!("eyes open ({blinks} of the other {} frames blink)", g.len() - 1));
            }
            let fs = subj[best].as_ref().and_then(|m| m.sharpness);
            if fs.is_some_and(|f| max_face > 0.0 && f >= max_face) {
                why.push("the sharpest face".into());
            } else if best_q > 0.0 && quality(signals[best].as_ref().unwrap()) >= best_q {
                why.push("the sharpest frame".into());
            }
            let aesthetic = |i: usize| signals[i].as_ref().unwrap().scene.as_ref().and_then(|c| c.aesthetic);
            if let Some(a) = aesthetic(best)
                && g.iter().all(|&j| aesthetic(j).is_none_or(|b| b <= a))
            {
                why.push("the best composition (Apple's aesthetics score)".into());
            }
            if why.is_empty() {
                why.push("as sharp as the rest and taken later".into());
            }
            verdicts[best].reasons.push(format!("best of {} in its {what}: {}", g.len(), why.join(", ")));
            let kb = g.iter().position(|&j| j == best).unwrap_or(0) + 1;
            for (k, &j) in g.iter().enumerate() {
                if j != best && good(&verdicts[j]) {
                    verdicts[j].reasons.push(format!("frame {} of {}: frame {kb} is its {what}'s best", k + 1, g.len()));
                }
            }
        } else if g.len() > 1 {
            for &j in g {
                verdicts[j].reasons.push(match kind {
                    StackKind::Bracket => format!("one of a bracket of {}: kept together, no best frame", g.len()),
                    StackKind::Hdr | StackKind::Nr => {
                        format!("one of {} frames merged into one photo: kept together, no best frame", g.len())
                    }
                    _ => "made by a tool from its stack's original: kept together, no best frame".into(),
                });
            }
        } else if verdicts[best].pick {
            let open = subj[best].as_ref().is_some_and(|m| m.judged > 0 && m.closed == 0);
            verdicts[best].reasons.push(if open { "sharp, eyes open".into() } else { "sharp".into() });
        }
        if g.len() > 1 {
            let id = stacks.len();
            for &i in g {
                verdicts[i].stack = Some(id);
            }
            let (faces, everyone) = best_faces(&subj, g, o, &rank);
            stacks.push(Stack { kind, members: g.to_vec(), best, faces, everyone });
        }
    }
    Report { stacks, verdicts }
}

/// One person's best face in a group shot's stack (E-A3): where the editor swaps it from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BestFace {
    /// The person, numbered by place in the frame with the most faces (left to right).
    pub subject: usize,
    /// The shot (index into the shot list) with their best face, and the face's box (fractions).
    pub frame: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Their eyes are open there (None: couldn't be judged).
    pub open: Option<bool>,
}

/// How many of a group shot's people look good in one frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FrameFaces {
    pub frame: usize,
    /// People with open eyes and a face at least half as sharp as their sharpest in the stack.
    pub good: usize,
    pub of: usize,
}

/// E-A3: in a stack of group shots (two main faces or more), each person's best face (eyes open
/// first, then sharpest) and the frames ranked by how many people look good in them (ties by the
/// burst rank). Empty for stacks without a group.
fn best_faces(subj: &[Option<Subjects>], g: &[usize], o: &Options, rank: &dyn Fn(usize, usize) -> f32) -> (Vec<BestFace>, Vec<FrameFaces>) {
    let Some(reference) = g
        .iter()
        .copied()
        .filter(|&i| subj[i].as_ref().is_some_and(|m| m.faces.len() >= 2))
        .max_by_key(|&i| subj[i].as_ref().map(|m| m.faces.len()).unwrap_or(0))
    else {
        return (vec![], vec![]);
    };
    let mut people: Vec<Face> = subj[reference].as_ref().map(|m| m.faces.clone()).unwrap_or_default();
    people.sort_by(|a, b| a.x.total_cmp(&b.x));
    let open = |f: &Face| f.closed.map(|c| c < o.eyes_closed);
    let mut faces = vec![];
    // Each person's face in each frame.
    let seen: Vec<Vec<Option<&Face>>> = people
        .iter()
        .map(|p| g.iter().map(|&i| subj[i].as_ref().and_then(|m| m.faces.iter().find(|f| same_subject(p, f)))).collect())
        .collect();
    let mut sharpest = vec![0f32; people.len()];
    for (k, row) in seen.iter().enumerate() {
        sharpest[k] = row.iter().flatten().filter_map(|f| f.sharpness).fold(0f32, f32::max);
        let best = row.iter().enumerate().filter_map(|(j, f)| f.map(|f| (j, f))).max_by(|(_, a), (_, b)| {
            (open(a) == Some(true)).cmp(&(open(b) == Some(true))).then(a.sharpness.unwrap_or(0.0).total_cmp(&b.sharpness.unwrap_or(0.0)))
        });
        if let Some((j, f)) = best {
            faces.push(BestFace { subject: k, frame: g[j], x: f.x, y: f.y, w: f.w, h: f.h, open: open(f) });
        }
    }
    let mut everyone: Vec<(FrameFaces, f32)> = g
        .iter()
        .enumerate()
        .map(|(j, &i)| {
            let good = seen
                .iter()
                .enumerate()
                .filter(|(k, row)| row[j].is_some_and(|f| open(f) == Some(true) && f.sharpness.unwrap_or(0.0) >= 0.5 * sharpest[*k]))
                .count();
            (FrameFaces { frame: i, good, of: people.len() }, rank(j, i))
        })
        .collect();
    everyone.sort_by(|a, b| b.0.good.cmp(&a.0.good).then(b.1.total_cmp(&a.1)));
    (faces, everyone.into_iter().map(|e| e.0).collect())
}

// ---------- cache ----------

#[derive(Default, Serialize, Deserialize)]
pub struct Cache {
    entries: std::collections::HashMap<String, Signals>,
    #[serde(skip)]
    dirty: bool,
    #[serde(skip)]
    file: Option<PathBuf>,
}

fn cache_key(p: &Path) -> String {
    let md = std::fs::metadata(p).ok();
    let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
    let mt =
        md.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{}|{size}|{mt}", p.display())
}

impl Cache {
    pub fn path() -> PathBuf {
        dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("shotseer").join("cull-v6.json") // v6: eye sharpness by re-blurring, sunglasses
    }
    pub fn load() -> Cache {
        Self::load_from(&Self::path())
    }
    /// Paths whose faces `engine` still has to measure (for a background pass outside the cache lock).
    pub fn faces_todo(&self, paths: &[PathBuf], engine: &Engine) -> Vec<PathBuf> {
        let id = engine.id();
        paths
            .iter()
            .filter(|p| self.entries.get(&cache_key(p)).is_none_or(|s| s.faces.as_ref().is_none_or(|f| f.engine != id)))
            .cloned()
            .collect()
    }
    /// Store a photo's measurements (from [`measure_with`]).
    pub fn put(&mut self, path: &Path, s: Signals) {
        self.entries.insert(cache_key(path), s);
        self.dirty = true;
    }
    /// A cache kept in another file (benchmarks and evaluations keep theirs apart).
    pub fn load_from(p: &Path) -> Cache {
        let mut c: Cache = std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        c.file = Some(p.to_path_buf());
        c
    }
    /// The cached measurements for `keys` (from [`key_of`]); `None` where a photo still has to be
    /// measured. Cheap: take the cache's lock for this, never for measuring (see [`measure_day`]).
    pub fn lookup(&self, keys: &[String]) -> Vec<Option<Signals>> {
        keys.iter().map(|k| self.entries.get(k).cloned()).collect()
    }
    /// Store a measurement made outside the lock, under the key it was looked up by.
    pub fn store(&mut self, key: &str, s: Signals) {
        self.entries.insert(key.to_string(), s);
        self.dirty = true;
    }
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let p = self.file.clone().unwrap_or_else(Self::path);
        let _ = crate::util::parent(&p).map(std::fs::create_dir_all);
        if let Ok(b) = serde_json::to_vec(self) {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
        self.dirty = false;
    }
}

// ---------- a day's measurements, without holding the cache ----------

/// A photo's cache key (path, size, modification time). It reads the file system: work keys out
/// before taking the cache's lock.
pub fn key_of(p: &Path) -> String {
    cache_key(p)
}

/// A day's analysis stopped because its cancel flag was set (the day was left, or analysed again).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

/// How far a day's measuring is: `progress(done, of)` is called once before the first photo and after
/// each one (photos already measured count as done), from whichever thread measured it (J3-12).
pub type Progress<'a> = &'a (dyn Fn(usize, usize) + Sync);

/// No one is watching.
pub fn no_progress(_: usize, _: usize) {}

/// Measure the photos `have` has no signals for, in parallel with `measure`, checking `cancel` before
/// each photo. Returns what was measured (also when cancelled, so finished work can still be cached)
/// and whether it was cancelled.
pub fn measure_missing<F>(
    paths: &[PathBuf],
    have: &[Option<Signals>],
    cancel: &AtomicBool,
    measure: F,
    progress: Progress,
) -> (Vec<(usize, Signals)>, bool)
where
    F: Fn(&Path) -> Option<Signals> + Sync,
{
    let todo: Vec<usize> = (0..paths.len()).filter(|&i| have[i].is_none()).collect();
    let done = std::sync::atomic::AtomicUsize::new(paths.len() - todo.len());
    progress(done.load(Ordering::Relaxed), paths.len());
    let fresh: Vec<(usize, Signals)> = todo
        .par_iter()
        .filter_map(|&i| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let s = measure(&paths[i]);
            progress(done.fetch_add(1, Ordering::Relaxed) + 1, paths.len());
            s.map(|s| (i, s))
        })
        .collect();
    (fresh, cancel.load(Ordering::Relaxed))
}

/// A day's measurements through a shared cache that is locked only to look up and to store: misses are
/// measured outside the lock (so other days, and anything else that needs the cache, never wait for an
/// analysis), and the pass stops early when `cancel` is set. What was measured before a cancel is kept.
pub fn measure_day<F>(
    cache: &Mutex<Option<Cache>>,
    paths: &[PathBuf],
    cancel: &AtomicBool,
    measure: F,
    progress: Progress,
) -> Result<Vec<Option<Signals>>, Cancelled>
where
    F: Fn(&Path) -> Option<Signals> + Sync,
{
    let keys: Vec<String> = paths.iter().map(|p| key_of(p)).collect();
    let lock = || cache.lock().unwrap_or_else(|p| p.into_inner());
    let mut have = lock().get_or_insert_with(Cache::load).lookup(&keys);
    let (fresh, cancelled) = measure_missing(paths, &have, cancel, measure, progress);
    if !fresh.is_empty() {
        let mut guard = lock();
        let c = guard.get_or_insert_with(Cache::load);
        for (i, s) in &fresh {
            c.store(&keys[*i], s.clone());
        }
        c.save();
    }
    if cancelled {
        return Err(Cancelled);
    }
    for (i, s) in fresh {
        have[i] = Some(s);
    }
    Ok(have)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(t: i64, sharpness: f32, faces: Option<Vec<Face>>) -> Option<Signals> {
        Some(Signals {
            sharpness,
            brightness: 0.4,
            clipped_dark: 0.0,
            clipped_bright: 0.0,
            detail: 0.2,
            dhash: 0,
            taken_ms: t,
            exposure_bias: None,
            exposure: None,
            aspect: 1.5,
            faces: faces.map(|faces| FaceSet { engine: "test".into(), faces }),
            scene: None,
        })
    }

    fn face(h: f32, closed: Option<f32>, sharpness: Option<f32>) -> Face {
        Face {
            x: 0.4,
            y: 0.3,
            w: h * 0.66,
            h,
            score: 0.9,
            turn: 0.5,
            closed,
            ear: None,
            sharpness,
            eye_px: 60.0,
            pitch: None,
            quality: None,
            eye_sharpness: None,
            head_sharpness: None,
            eyewear: false,
        }
    }

    #[test]
    fn burst_pick_prefers_open_eyes() {
        // Three frames of one moment; the sharpest (and latest) blinks.
        let s = vec![
            shot(0, 100.0, Some(vec![face(0.2, Some(0.1), Some(200.0))])),
            shot(300, 105.0, Some(vec![face(0.2, Some(0.05), Some(210.0))])),
            shot(600, 110.0, Some(vec![face(0.2, Some(0.9), Some(205.0))])),
        ];
        let r = analyse(&s, &Options::default());
        assert_eq!(r.stacks.len(), 1);
        assert_eq!(r.stacks[0].best, 1);
        assert!(r.verdicts[2].eyes_closed && !r.verdicts[2].pick);
        assert!(r.verdicts[1].pick);
    }

    #[test]
    fn no_faces_or_background_faces_are_not_punished() {
        // A tiny background face with closed eyes, and a photo without faces.
        let s = vec![shot(0, 100.0, Some(vec![face(0.01, Some(0.9), Some(5.0))])), shot(10_000, 100.0, Some(vec![]))];
        let r = analyse(&s, &Options::default());
        assert!(r.verdicts.iter().all(|v| !v.eyes_closed && !v.soft_face && v.pick));
        // A big face with closed eyes, and a small (crowd) one with closed eyes beside it: only the main one counts.
        let s = vec![shot(0, 100.0, Some(vec![face(0.3, Some(0.05), Some(200.0)), face(0.05, Some(0.9), None)]))];
        assert!(!analyse(&s, &Options::default()).verdicts[0].eyes_closed);
    }

    #[test]
    fn aesthetics_and_face_quality_rank_only_when_weighted_and_present() {
        // The shipped weights, from the IQA measurements in docs/research/faces.md: change them only
        // with new evidence there (and ADR 0006's addendum).
        let d = Options::default();
        assert_eq!((d.w_aesthetic, d.w_face_quality), (0.15, 0.0));
        // Two equally sharp frames; the earlier one looks better to Vision.
        let mut s = vec![shot(0, 100.0, Some(vec![face(0.2, Some(0.1), None)])), shot(300, 100.0, Some(vec![face(0.2, Some(0.1), None)]))];
        s[0].as_mut().unwrap().scene = Some(Scene { aesthetic: Some(0.6), ..Default::default() });
        s[1].as_mut().unwrap().scene = Some(Scene { aesthetic: Some(-0.2), ..Default::default() });
        // Shipped weights: a small aesthetic difference doesn't beat the later-frame preference…
        assert_eq!(analyse(&s, &Options::default()).stacks[0].best, 1);
        // …a large one does; without the term (weight 0) it never would.
        let mut big = s.clone();
        big[0].as_mut().unwrap().scene = Some(Scene { aesthetic: Some(0.9), ..Default::default() });
        big[1].as_mut().unwrap().scene = Some(Scene { aesthetic: Some(-0.9), ..Default::default() });
        assert_eq!(analyse(&big, &Options::default()).stacks[0].best, 0);
        assert_eq!(analyse(&big, &Options { w_aesthetic: 0.0, ..Options::default() }).stacks[0].best, 1);
        let o = Options { w_aesthetic: 0.3, ..Options::default() };
        assert_eq!(analyse(&s, &o).stacks[0].best, 0);
        // Without scores (an engine that has none) the term is off: same as the shipped rule.
        let bare: Vec<_> = s
            .iter()
            .cloned()
            .map(|x| {
                x.map(|mut x| {
                    x.scene = None;
                    x
                })
            })
            .collect();
        assert_eq!(analyse(&bare, &o).stacks[0].best, 1);
        // Face capture quality likewise.
        let mut q = bare.clone();
        q[0].as_mut().unwrap().faces.as_mut().unwrap().faces[0].quality = Some(0.9);
        q[1].as_mut().unwrap().faces.as_mut().unwrap().faces[0].quality = Some(0.2);
        assert_eq!(analyse(&q, &Options::default()).stacks[0].best, 1);
        assert_eq!(analyse(&q, &Options { w_face_quality: 0.3, ..Options::default() }).stacks[0].best, 0);
    }

    #[test]
    fn soft_face_in_a_sharp_burst() {
        let s = vec![
            shot(0, 100.0, Some(vec![face(0.2, Some(0.1), Some(300.0))])),
            shot(300, 100.0, Some(vec![face(0.2, Some(0.1), Some(60.0))])),
        ];
        let r = analyse(&s, &Options::default());
        assert!(r.verdicts[1].soft_face && !r.verdicts[1].blurry);
        assert_eq!(r.stacks[0].best, 0);
    }

    fn at(f: Face, x: f32) -> Face {
        Face { x, ..f }
    }

    #[test]
    fn a_bracket_gets_no_best_frame_and_no_soft_verdicts() {
        // J3-04: three exposures of one scene; the dark one measures much softer.
        let mut s = vec![shot(0, 100.0, None), shot(300, 20.0, None), shot(600, 90.0, None)];
        for (x, ev) in s.iter_mut().zip([0.0, -2.0, 2.0]) {
            x.as_mut().unwrap().exposure_bias = Some(ev);
        }
        let r = analyse(&s, &Options::default());
        assert_eq!(r.stacks[0].kind, StackKind::Bracket);
        assert_eq!(r.stacks[0].best, 0, "the first frame stands for it");
        assert!(r.verdicts.iter().all(|v| !v.blurry), "{:?}", r.verdicts);
        assert!(r.verdicts[1].reasons.iter().any(|x| x.contains("bracket of 3")));
        // The same frames as a burst: the soft one is called soft, with how soft.
        let g = [Group { members: vec![0, 1, 2], kind: StackKind::Burst, top: None }];
        let r = analyse_groups(&s, &g, &Options::default());
        assert!(r.verdicts[1].blurry);
        assert_eq!(r.verdicts[1].reasons, ["soft: 20% as sharp as the sharpest frame of its burst"]);
        // A tool's stack keeps its top (the original) and calls nothing soft either.
        let g = [Group { members: vec![0, 1], kind: StackKind::Tool, top: Some(1) }];
        let r = analyse_groups(&s, &g, &Options::default());
        assert_eq!(r.stacks[0].best, 1);
        assert!(!r.verdicts[1].blurry);
    }

    #[test]
    fn every_call_says_why() {
        // E-A4: a burst of three people; frame 0 has two of three blinking, frame 2 a soft face.
        let three = |closed: [f32; 3], sharp: f32| {
            Some(vec![
                at(face(0.2, Some(closed[0]), Some(sharp)), 0.1),
                at(face(0.2, Some(closed[1]), Some(sharp)), 0.4),
                at(face(0.2, Some(closed[2]), Some(sharp)), 0.7),
            ])
        };
        let s = vec![
            shot(0, 100.0, three([0.9, 0.9, 0.1], 200.0)),
            shot(300, 100.0, three([0.1, 0.1, 0.1], 200.0)),
            shot(600, 100.0, three([0.1, 0.1, 0.1], 40.0)),
        ];
        let r = analyse(&s, &Options::default());
        assert_eq!(r.stacks[0].best, 1);
        assert_eq!(r.verdicts[0].reasons, ["eyes closed (2 of 3 faces)"]);
        assert_eq!(r.verdicts[2].reasons, ["focus missed the face: 20% as sharp as the same face in its burst's best"]);
        assert_eq!(r.verdicts[1].reasons, ["best of 3 in its burst: eyes open (1 of the other 2 frames blink), the sharpest face"]);
        // A good single says so too.
        let r = analyse(&[shot(0, 100.0, Some(vec![face(0.3, Some(0.1), Some(100.0))]))], &Options::default());
        assert_eq!(r.verdicts[0].reasons, ["sharp, eyes open"]);
    }

    #[test]
    fn focus_on_the_ear_not_the_eye_is_called_with_its_numbers() {
        // E-A4: two frames of one moment, faces equally sharp overall; in the first the eyes are a
        // fifth as sharp as the ear (the focus point slipped), in the second they're the sharpest.
        let eyes =
            |e: f32, h: f32| Some(vec![Face { eye_sharpness: Some(e), head_sharpness: Some(h), ..face(0.3, Some(0.1), Some(200.0)) }]);
        let s = vec![shot(0, 100.0, eyes(40.0, 200.0)), shot(300, 100.0, eyes(190.0, 200.0))];
        let r = analyse(&s, &Options::default());
        assert!(r.verdicts[0].soft_face && !r.verdicts[0].pick, "{:?}", r.verdicts[0]);
        assert_eq!(r.verdicts[0].reasons, ["focus on the ear, not the eye: the eyes are 20% as sharp as the sharpest part of the head"]);
        assert_eq!(r.stacks[0].best, 1, "the frame with sharp eyes is the burst's best");
        assert!(!r.verdicts[1].soft_face && r.verdicts[1].pick);
        // Even as the later frame (the burst's usual preference), the soft-eyed one loses.
        let s = vec![shot(0, 100.0, eyes(190.0, 200.0)), shot(300, 100.0, eyes(40.0, 200.0))];
        assert_eq!(analyse(&s, &Options::default()).stacks[0].best, 0);
        // A single shot is called too; faces measured before this measure (None) are never called.
        let r = analyse(&[shot(0, 100.0, eyes(30.0, 200.0))], &Options::default());
        assert!(r.verdicts[0].soft_face && r.verdicts[0].reasons[0].contains("15% as sharp"), "{:?}", r.verdicts[0]);
        assert!(!analyse(&[shot(0, 100.0, Some(vec![face(0.3, Some(0.1), Some(200.0))]))], &Options::default()).verdicts[0].soft_face);
        // A whole soft face is still "focus missed the face", not this.
        let s = vec![
            shot(0, 100.0, Some(vec![Face { eye_sharpness: Some(10.0), head_sharpness: Some(12.0), ..face(0.3, Some(0.1), Some(40.0)) }])),
            shot(300, 100.0, eyes(190.0, 200.0)),
        ];
        assert!(analyse(&s, &Options::default()).verdicts[0].reasons[0].starts_with("focus missed the face"));
    }

    #[test]
    fn sunglasses_are_neither_a_blink_nor_a_missed_focus() {
        // The owner's day at the beach: sharp faces behind sunglasses were called "focus missed the
        // eyes" (the lenses are flat) and sometimes "eyes closed" (the lids the engine guessed).
        // Behind sunglasses the face's own sharpness speaks for the eyes, even from a cache entry
        // that still carries eye numbers.
        let shades = |e: Option<f32>, closed: Option<f32>| {
            Some(vec![Face { eyewear: true, eye_sharpness: e, head_sharpness: e.map(|_| 200.0), ..face(0.3, closed, Some(200.0)) }])
        };
        for (e, closed) in [(None, None), (Some(10.0), Some(0.9))] {
            let r = analyse(&[shot(0, 100.0, shades(e, closed))], &Options::default());
            let v = &r.verdicts[0];
            assert!(!v.eyes_closed && !v.soft_face && v.pick, "{v:?}");
        }
        // A face behind sunglasses that the focus missed is still called.
        let s =
            vec![shot(0, 100.0, shades(None, None)), shot(300, 100.0, Some(vec![Face { eyewear: true, ..face(0.3, None, Some(40.0)) }]))];
        assert!(analyse(&s, &Options::default()).verdicts[1].reasons[0].starts_with("focus missed the face"));
    }

    #[test]
    fn each_persons_best_face_in_a_group_burst() {
        // E-A3: Ann (left) blinks in frame 1; Ben (right) blinks in frame 0 and is sharpest in frame 2.
        let pair = |ann: (f32, f32), ben: (f32, f32)| {
            Some(vec![at(face(0.2, Some(ann.0), Some(ann.1)), 0.1), at(face(0.2, Some(ben.0), Some(ben.1)), 0.6)])
        };
        let s = vec![
            shot(0, 100.0, pair((0.1, 300.0), (0.9, 300.0))),
            shot(300, 100.0, pair((0.9, 300.0), (0.1, 250.0))),
            shot(600, 100.0, pair((0.1, 280.0), (0.1, 310.0))),
        ];
        let r = analyse(&s, &Options::default());
        let st = &r.stacks[0];
        let best: Vec<(usize, usize, Option<bool>)> = st.faces.iter().map(|f| (f.subject, f.frame, f.open)).collect();
        assert_eq!(best, [(0, 0, Some(true)), (1, 2, Some(true))], "Ann's best is frame 0, Ben's frame 2");
        assert_eq!(st.everyone[0], FrameFaces { frame: 2, good: 2, of: 2 }, "only frame 2 has everyone sharp with eyes open");
        assert_eq!(st.everyone.iter().map(|f| f.good).collect::<Vec<_>>(), [2, 1, 1]);
        // One person: not a group shot.
        assert!(
            analyse(
                &[shot(0, 1.0, Some(vec![face(0.2, Some(0.1), Some(1.0))])), shot(10, 1.0, Some(vec![face(0.2, Some(0.1), Some(1.0))]))],
                &Options::default()
            )
            .stacks[0]
                .faces
                .is_empty()
        );
    }

    /// A cache in its own file, holding `paths[..cached]` already measured.
    fn day(n: usize, cached: usize) -> (tempfile::TempDir, Vec<PathBuf>, Mutex<Option<Cache>>) {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = (0..n).map(|i| dir.path().join(format!("P{i:04}.JPG"))).collect();
        for p in &paths {
            std::fs::write(p, b"x").unwrap();
        }
        let mut cache = Cache::load_from(&dir.path().join("cull.json"));
        for p in &paths[..cached] {
            cache.put(p, shot(0, 1.0, None).unwrap());
        }
        (dir, paths, Mutex::new(Some(cache)))
    }

    #[test]
    fn measure_day_measures_outside_the_cache_lock() {
        // R9: while a day's photos are measured, the cache is free (another day, a face pass, ...).
        let (_dir, paths, cache) = day(6, 2);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let gate = Mutex::new(()); // one probe at a time: two probing threads would see each other's try_lock
        let seen = Mutex::new(vec![]);
        let got = measure_day(
            &cache,
            &paths,
            &AtomicBool::new(false),
            |_| {
                let _probe = gate.lock().unwrap();
                assert!(cache.try_lock().is_ok(), "the cache is locked while measuring");
                calls.fetch_add(1, Ordering::Relaxed);
                shot(5, 2.0, None)
            },
            &|done, of| seen.lock().unwrap().push((done, of)),
        )
        .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 4, "cached photos are not measured again");
        // J3-12: progress from the cached two, one step per photo measured, to all six.
        let mut seen = seen.into_inner().unwrap();
        assert_eq!(seen[0], (2, 6), "the cached photos count as done from the start");
        seen.sort();
        assert_eq!(seen, [(2, 6), (3, 6), (4, 6), (5, 6), (6, 6)]);
        assert!(got.iter().all(Option::is_some));
        // Stored: a second pass measures nothing.
        let again = measure_day(&cache, &paths, &AtomicBool::new(false), |_| panic!("measured twice"), &no_progress).unwrap();
        assert_eq!(again, got);
    }

    #[test]
    fn measure_day_stops_when_cancelled_and_keeps_what_it_measured() {
        let (_dir, paths, cache) = day(400, 0);
        let cancel = AtomicBool::new(false);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let r = measure_day(
            &cache,
            &paths,
            &cancel,
            |_| {
                // The day is left after its first photo.
                if calls.fetch_add(1, Ordering::Relaxed) == 0 {
                    cancel.store(true, Ordering::Relaxed);
                }
                shot(0, 1.0, None)
            },
            &no_progress,
        );
        assert_eq!(r, Err(Cancelled));
        let n = calls.load(Ordering::Relaxed);
        // Photos already being measured on other threads finish; nothing new starts.
        assert!(n >= 1 && n <= 1 + rayon::current_num_threads(), "measured {n} of 400 after the cancel");
        let keys: Vec<String> = paths.iter().map(|p| key_of(p)).collect();
        let kept = cache.lock().unwrap().as_ref().unwrap().lookup(&keys).iter().filter(|s| s.is_some()).count();
        assert_eq!(kept, n, "finished measurements are cached");
        // Cancelled before it starts: nothing is measured.
        let r = measure_day(&cache, &paths, &AtomicBool::new(true), |_| panic!("measured after a cancel"), &no_progress);
        assert_eq!(r, Err(Cancelled));
    }
}
