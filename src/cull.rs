//! Culling: group similar shots into stacks, flag blurry frames and misfires,
//! and pick the best of each stack. Classical image measures for now, built so
//! learned models (embeddings, faces, aesthetics) can add signals later.
//!
//! Everything works from the camera's embedded preview at ~1024 px, so a day
//! of 40 MB RAWs is analysed in seconds, and results are cached per file.

use crate::media::{Item, Kind, read_meta};
use image::{GrayImage, imageops};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StackKind {
    /// Several frames of the same moment.
    Burst,
    /// Exposure-bracketed frames (exposure compensation steps).
    Bracket,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stack {
    pub kind: StackKind,
    /// Indices into the analysed shot list, in time order.
    pub members: Vec<usize>,
    /// Index (into the shot list) of the suggested best frame.
    pub best: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Verdict {
    pub blurry: bool,
    pub misfire: bool,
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

pub struct Options {
    /// Max gap between consecutive frames in one stack.
    pub max_gap_ms: i64,
    /// Max dHash distance (of 64 bits) between neighbours in a stack.
    pub max_hash_distance: u32,
    /// A frame is blurry below this share of its stack's sharpest frame…
    pub blur_vs_stack: f32,
    /// …or below this share of the day's median sharpness.
    pub blur_vs_day: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { max_gap_ms: 2500, max_hash_distance: 18, blur_vs_stack: 0.40, blur_vs_day: 0.0 }
    }
}

/// Measure one photo from its preview.
pub fn measure(path: &Path) -> Option<Signals> {
    // Sharpness is judged on the full-size preview: a camera's small preview hides soft focus.
    let img = crate::preview::decode_from(path, 1024, u32::MAX)?;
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
    tile_energy.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
        exposure_bias: meta.and_then(|m| m.exposure_bias),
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
pub fn measure_all(paths: &[PathBuf], cache: &mut Cache) -> Vec<Option<Signals>> {
    let keys: Vec<String> = paths.iter().map(|p| cache_key(p)).collect();
    let todo: Vec<(usize, &PathBuf)> = paths.iter().enumerate().filter(|(i, _)| !cache.entries.contains_key(&keys[*i])).collect();
    let fresh: Vec<(usize, Option<Signals>)> = todo.par_iter().map(|(i, p)| (*i, measure(p))).collect();
    for (i, s) in fresh {
        if let Some(s) = s {
            cache.entries.insert(keys[i].clone(), s);
            cache.dirty = true;
        }
    }
    keys.iter().map(|k| cache.entries.get(k).cloned()).collect()
}

fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Group, flag and rank. `signals` is in shot (time) order.
pub fn analyse(signals: &[Option<Signals>], o: &Options) -> Report {
    let n = signals.len();
    let mut verdicts = vec![Verdict::default(); n];

    // Misfires: blank, black or white frames.
    for (i, s) in signals.iter().enumerate() {
        let Some(s) = s else { continue };
        let v = &mut verdicts[i];
        if s.brightness < 0.04 || s.clipped_dark > 0.85 {
            v.misfire = true;
            v.reasons.push("almost black".into());
        } else if s.brightness > 0.96 || s.clipped_bright > 0.85 {
            v.misfire = true;
            v.reasons.push("blown out".into());
        } else if s.detail < 0.025 {
            v.misfire = true;
            v.reasons.push("no detail".into());
        }
    }

    // Stacks: consecutive frames close in time that also look alike.
    let mut order: Vec<usize> = (0..n).filter(|&i| signals[i].is_some()).collect();
    order.sort_by_key(|&i| signals[i].as_ref().unwrap().taken_ms);
    let mut groups: Vec<Vec<usize>> = vec![];
    for &i in &order {
        let s = signals[i].as_ref().unwrap();
        let join = groups.last().and_then(|g| g.last()).is_some_and(|&j| {
            let p = signals[j].as_ref().unwrap();
            let bracket_step = s.exposure_bias.is_some() && p.exposure_bias.is_some() && s.exposure_bias != p.exposure_bias;
            s.taken_ms - p.taken_ms <= o.max_gap_ms
                && (hamming(s.dhash, p.dhash) <= o.max_hash_distance || (bracket_step && hamming(s.dhash, p.dhash) <= 28))
        });
        if join {
            groups.last_mut().unwrap().push(i);
        } else {
            groups.push(vec![i]);
        }
    }

    // Day-level sharpness reference (median of non-misfires).
    let mut sharp: Vec<f32> = order.iter().filter(|&&i| !verdicts[i].misfire).map(|&i| signals[i].as_ref().unwrap().sharpness).collect();
    sharp.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let day_median = sharp.get(sharp.len() / 2).copied().unwrap_or(0.0);

    let quality = |s: &Signals| -> f32 {
        // Sharpness dominates; clipping costs.
        s.sharpness.sqrt() * (1.0 - (s.clipped_bright * 2.0).min(0.6)) * (1.0 - (s.clipped_dark * 1.5).min(0.5))
    };

    let mut stacks = vec![];
    for g in &groups {
        let best_q = g.iter().filter(|&&i| !verdicts[i].misfire).map(|&i| quality(signals[i].as_ref().unwrap())).fold(0f32, f32::max);
        let max_sharp = g.iter().map(|&i| signals[i].as_ref().unwrap().sharpness).fold(0f32, f32::max);
        for &i in g {
            let s = signals[i].as_ref().unwrap();
            let v = &mut verdicts[i];
            v.score = if best_q > 0.0 { (quality(s) / best_q).min(1.0) } else { 0.0 };
            if !v.misfire {
                if g.len() > 1 && s.sharpness < max_sharp * o.blur_vs_stack {
                    v.blurry = true;
                    v.reasons.push("softer than the rest of its stack".into());
                } else if day_median > 0.0 && s.sharpness < day_median * o.blur_vs_day {
                    v.blurry = true;
                    v.reasons.push("much softer than the day's other shots".into());
                }
            }
        }
        // Best frame: sharpest relative to the burst, with a small preference for later frames.
        // Measured on 596 bursts where you exported some frames but not others: this matches your
        // pick 45.5% of the time (sharpness alone 41.9%, random 36.8%) and never chooses a soft frame.
        let n = g.len().max(2) as f32 - 1.0;
        let rank = |k: usize, i: usize| {
            let s = signals[i].as_ref().unwrap();
            let rel = if best_q > 0.0 { quality(s) / best_q } else { 0.0 };
            rel + 0.15 * (k as f32 / n)
        };
        let best = g
            .iter()
            .enumerate()
            .filter(|(_, i)| !verdicts[**i].misfire)
            .max_by(|(ka, a), (kb, b)| rank(*ka, **a).partial_cmp(&rank(*kb, **b)).unwrap())
            .map(|(_, i)| *i)
            .unwrap_or(g[0]);
        if g.len() > 1 {
            let biases: std::collections::HashSet<i64> =
                g.iter().filter_map(|&i| signals[i].as_ref().unwrap().exposure_bias).map(|b| (b * 10.0).round() as i64).collect();
            let kind = if biases.len() > 1 { StackKind::Bracket } else { StackKind::Burst };
            let id = stacks.len();
            for &i in g {
                verdicts[i].stack = Some(id);
            }
            stacks.push(Stack { kind, members: g.clone(), best });
            verdicts[best].pick = !verdicts[best].misfire && !verdicts[best].blurry;
        } else {
            let v = &mut verdicts[best];
            v.pick = !v.misfire && !v.blurry;
        }
    }
    Report { stacks, verdicts }
}

// ---------- cache ----------

#[derive(Default, Serialize, Deserialize)]
pub struct Cache {
    entries: std::collections::HashMap<String, Signals>,
    #[serde(skip)]
    dirty: bool,
}

fn cache_key(p: &Path) -> String {
    let md = std::fs::metadata(p).ok();
    let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
    let mt = md
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("v1|{}|{size}|{mt}", p.display())
}

impl Cache {
    pub fn path() -> PathBuf {
        dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("siftshot").join("cull-v2.json") // v2: SIMD area-average downscale
    }
    pub fn load() -> Cache {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let p = Self::path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec(self) {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
        self.dirty = false;
    }
}
