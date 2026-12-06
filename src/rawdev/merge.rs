//! Sets the camera shot to be merged (the A7 V's Shooting for HDR and NR Shooting: 4, 8 or 16 RAWs at
//! 30 fps, marked in Sony's maker note, [`crate::media::Meta::multi_frame`]) developed as one photo.
//!
//! The frames are merged on their sensor data, before the develop: each one lined up on the reference
//! frame (a shift per 64 px tile, in whole 2×2 quads so the colour pattern stays in step, found coarse to
//! fine on a picture of the quads' brightness), then every sample averaged with its matches, each frame
//! weighted by the light it took in, a frame's quad left out where it clipped or where it differs from the
//! reference by more than its noise (something moved: a ghost). An NR set averages frames of one
//! exposure (four frames: half the noise). An HDR set's frames are brought to the reference's exposure
//! first, so the highlights come from the darker frames and the shadows from the brighter: the scene's
//! whole range, scene-linear. Then a local tone map (as Lightroom's Highlights and Shadows act on its
//! merged HDR DNG) brings it into the picture: the brightness of large areas, smoothed by an edge-aware
//! filter, has its bright end brought down ([`Params::highlights`], Amount) and its dark end lifted
//! ([`Params::shadows`]), each area's own detail kept on top, the mid-tones left where the camera put
//! them. The tone map aims in display terms through the reference's camera match (its curve read
//! backwards), so the camera's picture decides only the colour and the mid-tones' look, never where the
//! ends clip. What it brought down is handed to the develop's HDR gain plane, so an HDR screen or export
//! shows those lights above SDR white again ([`Toned::restore`]). The result is a [`Mosaic`] like any
//! raw's, developed with the reference frame's camera match.
//!
//! The reference: an NR set's first frame; an HDR set's middle exposure (the A7 V shoots −2, 0, +2, 0 EV:
//! a 0 EV frame). The stack's top (the edit's key) is its first frame either way.

use super::sensor::{self, Mosaic};
use crate::stacks::Kind;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A set to merge, its frames in shot order.
#[derive(Debug, Clone, PartialEq)]
pub struct Set {
    pub kind: Kind,
    pub frames: Vec<PathBuf>,
    /// The frame the others are lined up on and brought to (its exposure, its camera match).
    pub reference: usize,
    /// Each frame's light against the reference's, in stops (an HDR set's −2, 0, +2, 0).
    pub stops: Vec<f64>,
}

/// The merge's sliders (Edit's Merge section), −100…100, 0 Shotseer's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Params {
    /// Ghosting: how strictly a frame is left out where something moved (+ stricter, − more lenient).
    pub ghost: i16,
    /// NR: below 0 the other frames count for less (−100: the reference alone); above 0 the develop's
    /// colour noise reduction reaches further.
    pub smooth: i16,
    /// HDR, Amount: how far the bright end of the range is brought down into the picture (+ more, −
    /// less: −100 clips at the reference's white).
    pub highlights: i16,
    /// HDR: how far large dark areas are lifted with the brighter frames' clean light (0: about ¾ of a
    /// stop where it's darkest; +100 1½ stops; −100 as the reference exposed them).
    pub shadows: i16,
}

impl Params {
    /// The edit's Merge sliders.
    pub fn of(e: &crate::develop::Edit) -> Params {
        let v = |x: f32| x.clamp(-100.0, 100.0).round() as i16;
        Params { ghost: v(e.merge_ghost), smooth: v(e.merge_smooth), highlights: v(e.merge_highlights), shadows: v(e.merge_shadows) }
    }

    /// For a `thumb://` address (`&mg=`): the four values, comma separated.
    pub fn query(&self) -> String {
        format!("{},{},{},{}", self.ghost, self.smooth, self.highlights, self.shadows)
    }

    pub fn parse(s: &str) -> Option<Params> {
        let v: Vec<i16> = s.split(',').map(|x| x.trim().parse::<i16>().ok().map(|v| v.clamp(-100, 100))).collect::<Option<_>>()?;
        let [ghost, smooth, highlights, shadows] = v[..] else { return None };
        Some(Params { ghost, smooth, highlights, shadows })
    }

    /// The develop's colour noise reduction radius for a set: the develop's own, reaching further with
    /// Smoothness above 0 (an NR set's).
    pub fn chroma(&self, base: usize) -> usize {
        base + (self.smooth.max(0) as usize).div_ceil(50)
    }
}

/// The frames a set's number may be away from a frame's: 16 frames a set.
const NEAR: i64 = 16;

/// Bumped when a merge's output changes, so cached develops of a set's frames are made again.
pub const VERSION: u32 = 5;

/// The set `path` is a frame of: the frames beside it in its folder (by number, same name and extension)
/// the camera marked too, of the same body, chained at most [`crate::stacks::BURST_GAP_MS`] apart while
/// their place in the set counts up, as the library's stacks find them. None for a photo that isn't one, or a set of one.
pub fn set_of(path: &Path) -> Option<Set> {
    let item = crate::media::Item::from_path(path).filter(|i| i.multi_frame)?;
    let dir = path.parent()?;
    let stem = path.file_stem()?.to_str()?;
    let ext = path.extension()?.to_str()?;
    let digits = stem.chars().rev().take_while(char::is_ascii_digit).count();
    let (prefix, num) = stem.split_at(stem.len() - digits);
    let n: i64 = num.parse().ok()?;
    let ms = |i: &crate::media::Item| i.taken.and_utc().timestamp_millis() + i.subsec_ms.unwrap_or(0) as i64;
    let mut near: Vec<(i64, crate::media::Item)> = ((n - NEAR).max(0)..=n + NEAR)
        .filter_map(|k| {
            let p = if k == n { path.to_path_buf() } else { dir.join(format!("{prefix}{k:0digits$}.{ext}")) };
            let i = if k == n { item.clone() } else { crate::media::Item::from_path(&p)? };
            (i.multi_frame && i.body == item.body).then(|| (ms(&i), i))
        })
        .collect();
    near.sort_by_key(|(t, _)| *t);
    let at = near.iter().position(|(_, i)| i.path == path)?;
    // Chained as the stacks chain them: close in time, and the count going on (a new set starts at 1).
    let link = |a: &(i64, crate::media::Item), b: &(i64, crate::media::Item)| {
        b.0 - a.0 <= crate::stacks::BURST_GAP_MS && !a.1.sequence.zip(b.1.sequence).is_some_and(|(x, y)| y <= x)
    };
    let (mut lo, mut hi) = (at, at);
    while lo > 0 && link(&near[lo - 1], &near[lo]) {
        lo -= 1;
    }
    while hi + 1 < near.len() && link(&near[hi], &near[hi + 1]) {
        hi += 1;
    }
    let run = &near[lo..=hi];
    if run.len() < 2 {
        return None;
    }
    let hdr = crate::stacks::is_bracket(run.iter().map(|(_, i)| (i.exposure_bias, i.exposure)));
    let light: Vec<f64> = run.iter().map(|(_, i)| i.exposure.unwrap_or(0.0)).collect();
    let reference = if hdr {
        let mut order: Vec<usize> = (0..run.len()).collect();
        order.sort_by(|&a, &b| light[a].total_cmp(&light[b]).then(a.cmp(&b)));
        order[(run.len() - 1) / 2]
    } else {
        0
    };
    Some(Set {
        kind: if hdr { Kind::Hdr } else { Kind::Nr },
        frames: run.iter().map(|(_, i)| i.path.clone()).collect(),
        reference,
        stops: light.iter().map(|l| l - light[reference]).collect(),
    })
}

/// A frame's sample, levelled: 0 at black, 1 at its white (not white balanced).
fn level(m: &Mosaic, x: usize, y: usize) -> f32 {
    let v = m.data[(m.oy + y) * m.stride + m.ox + x] as f32;
    ((v - m.black[y & 1][x & 1]) / (m.white - m.black[y & 1][x & 1]).max(1.0)).max(0.0)
}

/// Where a frame's sample counts as clipped (levelled).
const CLIP: f32 = 0.97;

/// A frame's quads (2×2) as one brightness each, levelled and brought to the reference's exposure by
/// `scale`, and whether any of its samples clipped.
fn quads(m: &Mosaic, scale: f32) -> (Vec<f32>, Vec<bool>, usize, usize) {
    let (qw, qh) = (m.w / 2, m.h / 2);
    let mut q = vec![0f32; qw * qh];
    let mut clipped = vec![false; qw * qh];
    q.par_chunks_mut(qw).zip(clipped.par_chunks_mut(qw)).enumerate().for_each(|(qy, (row, crow))| {
        for qx in 0..qw {
            let s =
                [level(m, 2 * qx, 2 * qy), level(m, 2 * qx + 1, 2 * qy), level(m, 2 * qx, 2 * qy + 1), level(m, 2 * qx + 1, 2 * qy + 1)];
            row[qx] = s.iter().sum::<f32>() / 4.0 * scale;
            crow[qx] = s.iter().any(|&v| v >= CLIP);
        }
    });
    (q, clipped, qw, qh)
}

/// How far each quad of a frame may count, by how close its brightest sample came to clipping: 1 up
/// to [`HEADROOM`] of the clip, falling smoothly to 0 at it, then held to its lowest over a few quads
/// and softened, so a frame hands over to the next gradually and around an edge, never at one quad
/// (a frame that counts fully until it clips draws a line wherever it does: around a dark object in
/// front of a window, where the brighter frames clip a little way out in their glare).
fn headroom(m: &Mosaic, qw: usize, qh: usize) -> Vec<f32> {
    let near: Vec<f32> = (0..qw * qh)
        .into_par_iter()
        .map(|q| {
            let (qx, qy) = (q % qw, q / qw);
            let top =
                [level(m, 2 * qx, 2 * qy), level(m, 2 * qx + 1, 2 * qy), level(m, 2 * qx, 2 * qy + 1), level(m, 2 * qx + 1, 2 * qy + 1)]
                    .into_iter()
                    .fold(0f32, f32::max);
            let t = ((CLIP - top) / (CLIP * (1.0 - HEADROOM))).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        })
        .collect();
    let r = (qw.max(qh) / 400).max(2);
    box_mean(&erode(&near, qw, qh, r), qw, qh, r)
}

/// A frame's noise as variance a·level + b (levelled units), from the frame alone: per tile, the
/// level and half the variance of the difference of each quad's two greens (the same light a sample
/// apart, so their difference is the noise), the median per band of level, a line through them
/// (the usual raw noise model: shot noise grows with the light, read noise doesn't). An X-Trans
/// or other pattern without two greens per quad: a flat model, every level alike.
fn noise_of(m: &Mosaic) -> (f32, f32) {
    let greens: Vec<(usize, usize)> = (0..4).filter(|&k| m.cfa[k / 2][k % 2] == 1).map(|k| (k % 2, k / 2)).collect();
    let [(g1x, g1y), (g2x, g2y)] = greens[..] else { return (0.0, 1e-5) };
    const T: usize = 16;
    let (qw, qh) = (m.w / 2, m.h / 2);
    let (tw, th) = (qw / T, qh / T);
    let tiles: Vec<(f32, f32)> = (0..tw * th)
        .into_par_iter()
        .map(|t| {
            let (tx, ty) = (t % tw * T, t / tw * T);
            let (mut s, mut d, mut d2) = (0f64, 0f64, 0f64);
            for qy in ty..ty + T {
                for qx in tx..tx + T {
                    let (a, b) = (level(m, 2 * qx + g1x, 2 * qy + g1y) as f64, level(m, 2 * qx + g2x, 2 * qy + g2y) as f64);
                    s += (a + b) / 2.0;
                    d += a - b;
                    d2 += (a - b) * (a - b);
                }
            }
            let n = (T * T) as f64;
            ((s / n) as f32, ((d2 / n - (d / n).powi(2)) / 2.0) as f32)
        })
        .collect();
    let mut bands: Vec<Vec<f32>> = vec![vec![]; 24];
    for (l, v) in &tiles {
        if *l < CLIP * HEADROOM {
            bands[((l.max(0.0).sqrt() * 24.0) as usize).min(23)].push(*v);
        }
    }
    let pts: Vec<(f32, f32)> = bands
        .iter()
        .enumerate()
        .filter(|(_, b)| b.len() >= 30)
        .filter_map(|(k, b)| Some((((k as f32 + 0.5) / 24.0).powi(2), median(b.clone())?)))
        .collect();
    if pts.len() < 2 {
        return (0.0, 1e-5);
    }
    let n = pts.len() as f32;
    let (mx, my) = (pts.iter().map(|p| p.0).sum::<f32>() / n, pts.iter().map(|p| p.1).sum::<f32>() / n);
    let sxx: f32 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let a = if sxx > 0.0 { (pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f32>() / sxx).max(1e-8) } else { 1e-8 };
    (a, (my - a * mx).max(1e-9))
}

/// Where a frame starts to hand over to the darker ones: this share of its clip.
const HEADROOM: f32 = 0.6;

/// The lowest value within `r` quads each way (separable).
fn erode(a: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let rows: Vec<f32> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            a[y * w + x.saturating_sub(r)..y * w + (x + r + 1).min(w)].iter().copied().fold(f32::INFINITY, f32::min)
        })
        .collect();
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            (y.saturating_sub(r)..(y + r + 1).min(h)).map(|yy| rows[yy * w + x]).fold(f32::INFINITY, f32::min)
        })
        .collect()
}

/// A picture `f` times smaller (box), for the coarse search.
fn shrink(a: &[f32], w: usize, h: usize, f: usize) -> (Vec<f32>, usize, usize) {
    let (sw, sh) = (w / f, h / f);
    let out: Vec<f32> = (0..sw * sh)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % sw * f, i / sw * f);
            let mut s = 0.0;
            for yy in y..y + f {
                s += a[yy * w + x..yy * w + x + f].iter().sum::<f32>();
            }
            s / (f * f) as f32
        })
        .collect();
    (out, sw, sh)
}

/// Mean absolute difference of `b` moved by (dx, dy) against `a` over the window [x0, x1) × [y0, y1),
/// where both are in the picture.
#[allow(clippy::too_many_arguments)]
fn cost(a: &[f32], b: &[f32], w: usize, h: usize, (x0, y0, x1, y1): (usize, usize, usize, usize), dx: isize, dy: isize) -> f32 {
    let (mut s, mut n) = (0f32, 0u32);
    for y in y0..y1 {
        let yy = y as isize + dy;
        if yy < 0 || yy >= h as isize {
            continue;
        }
        for x in x0..x1 {
            let xx = x as isize + dx;
            if xx < 0 || xx >= w as isize {
                continue;
            }
            s += (a[y * w + x] - b[yy as usize * w + xx as usize]).abs();
            n += 1;
        }
    }
    if n * 2 < ((x1 - x0) * (y1 - y0)) as u32 { f32::INFINITY } else { s / n as f32 }
}

/// The best move of `b` onto `a` in the window, ±`r` around `(px, py)`, a small cost for moving away
/// from it (flat areas keep what the coarser level found).
#[allow(clippy::too_many_arguments)]
fn search(
    a: &[f32],
    b: &[f32],
    w: usize,
    h: usize,
    win: (usize, usize, usize, usize),
    (px, py): (isize, isize),
    r: isize,
) -> (isize, isize) {
    // The guess first, and moving away costs a little more however flat the tile (a tile flat in both
    // frames, such as a clipped window, has no cost anywhere: it keeps the guess instead of going to a
    // corner of the search).
    let away = |dx: isize, dy: isize| ((dx - px).abs() + (dy - py).abs()) as f32;
    let mut best = (cost(a, b, w, h, win, px, py), (px, py));
    for dy in py - r..=py + r {
        for dx in px - r..=px + r {
            let c = cost(a, b, w, h, win, dx, dy) * (1.0 + 0.01 * away(dx, dy)) + 1e-4 * away(dx, dy);
            if c < best.0 {
                best = (c, (dx, dy));
            }
        }
    }
    best.1
}

/// Quads a tile is wide (64 px).
const TILE: usize = 32;

/// Each tile's move of a frame onto the reference, in quads, coarse to fine: the whole frame at 1/16
/// (±6: ±96 px, more than a hand moves in a 30 fps set), then each tile at 1/4 (±2 around it) and in quads (±2), then the part of a quad by a parabola
/// through the best cost and its neighbours (handheld frames move by fractions of a quad). `a`, `b`:
/// the quads' brightness, square-rooted and held below the clip (noise even, clipped areas alike).
type Moves = (Vec<(isize, isize)>, Vec<(f32, f32)>, usize, usize);

fn align(a: &[f32], b: &[f32], w: usize, h: usize) -> Moves {
    let (a4, w4, h4) = shrink(a, w, h, 4);
    let (b4, _, _) = shrink(b, w, h, 4);
    let (a16, w16, h16) = shrink(&a4, w4, h4, 4);
    let (b16, _, _) = shrink(&b4, w4, h4, 4);
    let g = search(&a16, &b16, w16, h16, (w16 / 8, h16 / 8, w16 * 7 / 8, h16 * 7 / 8), (0, 0), 6);
    let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let shifts = (0..tw * th)
        .into_par_iter()
        .map(|t| {
            let (tx, ty) = (t % tw * TILE, t / tw * TILE);
            let t4 = (tx / 4, ty / 4, ((tx + TILE) / 4).min(w4), ((ty + TILE) / 4).min(h4));
            let s4 = search(&a4, &b4, w4, h4, t4, (g.0 * 4, g.1 * 4), 2);
            let t1 = (tx, ty, (tx + TILE).min(w), (ty + TILE).min(h));
            let (dx, dy) = search(a, b, w, h, t1, (s4.0 * 4, s4.1 * 4), 2);
            let c = |x: isize, y: isize| cost(a, b, w, h, t1, x, y);
            let sub = |m: f32, c: f32, p: f32| {
                let d = m + p - 2.0 * c;
                if d > 0.0 && m.is_finite() && p.is_finite() { (0.5 * (m - p) / d).clamp(-0.5, 0.5) } else { 0.0 }
            };
            let c0 = c(dx, dy);
            ((dx, dy), (sub(c(dx - 1, dy), c0, c(dx + 1, dy)), sub(c(dx, dy - 1), c0, c(dx, dy + 1))))
        })
        .collect::<Vec<_>>();
    let (whole, part) = shifts.into_iter().unzip();
    (whole, part, tw, th)
}

/// The merged set: levelled samples (1 = the reference's white) of the reference frame's crop, and the
/// reference's mosaic (its pattern, white balance and size).
struct Merged {
    key: (Vec<PathBuf>, i16, i16),
    values: Arc<Vec<f32>>,
    /// Quads every frame clipped (only the reference's clipped value is left): white.
    blown: Vec<bool>,
    w: usize,
    h: usize,
    cfa: [[u8; 2]; 2],
    wb: [f32; 3],
}

/// The last merge, so the Edit view's sliders and the export that follows don't merge again.
static LAST: Mutex<Option<Arc<Merged>>> = Mutex::new(None);

/// Merge a set's frames on their sensor data (see the module's notes): None when the reference can't
/// be read (the develop falls back to the reference's own picture). Frames of another size or pattern
/// are left out.
fn merged(set: &Set, p: Params) -> Option<Arc<Merged>> {
    let key = (set.frames.clone(), p.ghost, p.smooth.min(0));
    // One merge at a time: the Edit view asks for its picture and gain plane at once, and they wait
    // for the first instead of each merging the set.
    static MERGING: Mutex<()> = Mutex::new(());
    let _one = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|m| m.key == key) {
        return Some(m.clone());
    }
    let t = std::time::Instant::now();
    let m = Arc::new(combine(set, p, key, &|i| sensor::read(&set.frames[i]))?);
    tracing::info!("merged {} frames ({:?}) in {:.1} s", set.frames.len(), set.kind, t.elapsed().as_secs_f32());
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(m.clone());
    Some(m)
}

/// [`merged`]'s work, each frame's mosaic from `read` (its index in the set).
fn combine(set: &Set, p: Params, key: (Vec<PathBuf>, i16, i16), read: &(dyn Fn(usize) -> Option<Mosaic> + Sync)) -> Option<Merged> {
    let r = read(set.reference).filter(|m| !m.rgb)?;
    if set.kind == Kind::Nr {
        return Some(wiener(set, p, key, r, read));
    }
    let (w, h) = (r.w & !1, r.h & !1);
    let (rq, rclip, qw, qh) = quads(&r, 1.0);
    let rroom = headroom(&r, qw, qh);
    // Each sample counts by the inverse of its noise in the reference's units (Granados et al.,
    // "Optimal HDR reconstruction with linear digital cameras", CVPR 2010): a frame's levelled value v
    // times `scale` has variance scale²·(a·v + b) from its own noise model. `unit` keeps the weights
    // near 1 (the reference's noise at a mid level).
    let (ra, rb) = noise_of(&r);
    let unit = ra * 0.1 + rb;
    tracing::debug!("merge: reference noise {ra:.2e}·level + {rb:.2e}");
    // Square roots, held below the clip of whichever frame clips first: even noise, clipped areas alike.
    let rooted = |q: &[f32], limit: f32| -> Vec<f32> { q.par_iter().map(|v| v.min(limit).sqrt()).collect() };
    // Smoothness below 0 weighs the other frames less.
    let others = 1.0 + p.smooth.min(0) as f32 / 100.0;
    let mut num: Vec<f32> = vec![0.0; w * h];
    let mut den: Vec<f32> = vec![0.0; w * h];
    // A frame's sample at (sx, sy) moved by (fx, fy) quads (−½…½): its colour's own grid (every
    // second sample) interpolated, so the pattern stays in step.
    let at = |m: &Mosaic, sx: isize, sy: isize, fx: f32, fy: f32| -> Option<f32> {
        let (x0, ax) = if fx >= 0.0 { (sx, fx) } else { (sx - 2, 1.0 + fx) };
        let (y0, ay) = if fy >= 0.0 { (sy, fy) } else { (sy - 2, 1.0 + fy) };
        if x0 < 0 || y0 < 0 || x0 as usize + 2 >= w || y0 as usize + 2 >= h {
            return None;
        }
        let (x0, y0) = (x0 as usize, y0 as usize);
        let top = level(m, x0, y0) * (1.0 - ax) + level(m, x0 + 2, y0) * ax;
        let bottom = level(m, x0, y0 + 2) * (1.0 - ax) + level(m, x0 + 2, y0 + 2) * ax;
        Some(top * (1.0 - ay) + bottom * ay)
    };
    type Weight<'a> = &'a (dyn Fn(usize, usize) -> Option<(f32, isize, isize, f32, f32)> + Sync);
    let add = |num: &mut [f32], den: &mut [f32], m: &Mosaic, scale: f32, weight: Weight| {
        num.par_chunks_mut(w).zip(den.par_chunks_mut(w)).enumerate().for_each(|(y, (nr, dr))| {
            for x in 0..w {
                if let Some((wt, sx, sy, fx, fy)) = weight(x, y)
                    && wt > 0.0
                    && let Some(v) = at(m, sx, sy, fx, fy)
                {
                    nr[x] += wt * v * scale;
                    dr[x] += wt;
                }
            }
        });
    };
    // The reference: towards its clip it counts less and less, so a darker frame's light wins there.
    add(&mut num, &mut den, &r, 1.0, &|x, y| {
        let q = (y / 2).min(qh - 1) * qw + (x / 2).min(qw - 1);
        Some((rroom[q].max(1e-6) * unit / (ra * rq[q] + rb), x as isize, y as isize, 0.0, 0.0))
    });
    let k = 2.5 * 2f32.powf(-(p.ghost as f32) / 50.0);
    for (i, f) in set.frames.iter().enumerate() {
        if i == set.reference || others <= 0.0 {
            continue;
        }
        let Some(m) = read(i).filter(|m| !m.rgb && (m.w & !1, m.h & !1) == (w, h) && m.cfa == r.cfa) else {
            tracing::warn!("merge: {} isn't a frame of the same size and pattern: left out", f.display());
            continue;
        };
        // Levelled values times `scale` are in the reference's units.
        let scale = 2f32.powf(-set.stops[i] as f32);
        let (fq, fclip, _, _) = quads(&m, scale);
        let room = headroom(&m, qw, qh);
        let (fa, fb) = noise_of(&m);
        tracing::debug!("merge: {} noise {fa:.2e}·level + {fb:.2e}", f.display());
        let limit = CLIP * scale.min(1.0);
        let (a, b) = (rooted(&rq, limit), rooted(&fq, limit));
        let (shifts, parts, tw, _) = align(&a, &b, qw, qh);
        let shift = |qx: usize, qy: usize| shifts[(qy / TILE) * tw + qx / TILE];
        // How far each quad is from the reference, smoothed over 3×3 quads, against the noise of the
        // pair at that brightness (the median over the frame, by eight brightness bands: most of it held
        // still).
        let diff: Vec<f32> = (0..qw * qh)
            .into_par_iter()
            .map(|q| {
                let (qx, qy) = (q % qw, q / qw);
                let (dx, dy) = shift(qx, qy);
                let (sx, sy) = (qx as isize + dx, qy as isize + dy);
                if sx < 0 || sy < 0 || sx >= qw as isize || sy >= qh as isize {
                    return f32::INFINITY;
                }
                (a[q] - b[sy as usize * qw + sx as usize]).abs()
            })
            .collect();
        let smooth: Vec<f32> = (0..qw * qh)
            .into_par_iter()
            .map(|q| {
                let (qx, qy) = (q % qw, q / qw);
                let mut s = 0.0;
                for yy in qy.saturating_sub(1)..=(qy + 1).min(qh - 1) {
                    for xx in qx.saturating_sub(1)..=(qx + 1).min(qw - 1) {
                        s += diff[yy * qw + xx];
                    }
                }
                s / 9.0
            })
            .collect();
        let band = |q: usize| ((a[q] / limit.sqrt()).clamp(0.0, 0.999) * 8.0) as usize;
        let mut bands: Vec<Vec<f32>> = vec![vec![]; 8];
        for q in (0..qw * qh).step_by(7) {
            if smooth[q].is_finite() && !rclip[q] {
                bands[band(q)].push(smooth[q]);
            }
        }
        let all_median = median(bands.iter().flatten().copied().collect()).unwrap_or(0.01);
        let noise: Vec<f32> =
            bands.into_iter().map(|b| if b.len() >= 64 { median(b).unwrap_or(all_median) } else { all_median }.max(1e-4)).collect();
        let weight: Vec<f32> = (0..qw * qh)
            .into_par_iter()
            .map(|q| {
                let (qx, qy) = (q % qw, q / qw);
                let (dx, dy) = shift(qx, qy);
                let (sx, sy) = ((qx as isize + dx) as usize, (qy as isize + dy) as usize);
                if !smooth[q].is_finite() || fclip[sy * qw + sx] {
                    return 0.0;
                }
                // Where the reference clipped there's nothing to compare: the frame's light is taken.
                let still = if rclip[q] { 1.0 } else { (2.0 - smooth[q] / (k * noise[band(q)])).clamp(0.0, 1.0) };
                let v = fq[sy * qw + sx] / scale;
                still * others * room[sy * qw + sx] * unit / (scale * scale * (fa * v + fb))
            })
            .collect();
        // A quad next to a ghost is left out too (its edge moved).
        let weight: Vec<f32> = (0..qw * qh)
            .into_par_iter()
            .map(|q| {
                let (qx, qy) = (q % qw, q / qw);
                let mut m = weight[q];
                for yy in qy.saturating_sub(1)..=(qy + 1).min(qh - 1) {
                    for xx in qx.saturating_sub(1)..=(qx + 1).min(qw - 1) {
                        m = m.min(weight[yy * qw + xx].max(weight[q] * 0.5));
                    }
                }
                m
            })
            .collect();
        add(&mut num, &mut den, &m, scale, &|x, y| {
            let (qx, qy) = ((x / 2).min(qw - 1), (y / 2).min(qh - 1));
            let (dx, dy) = shift(qx, qy);
            let (fx, fy) = parts[(qy / TILE) * tw + qx / TILE];
            Some((weight[qy * qw + qx], x as isize + 2 * dx, y as isize + 2 * dy, fx, fy))
        });
        tracing::debug!("merge: {} lined up ({:+.1} stops)", f.display(), set.stops[i]);
    }
    let values: Vec<f32> = num.par_iter().zip(&den).map(|(n, d)| if *d > 0.0 { n / d } else { 0.0 }).collect();
    let blown: Vec<bool> = (0..qw * qh)
        .into_par_iter()
        .map(|q| (0..4).map(|k| den[(2 * (q / qw) + k / 2) * w + 2 * (q % qw) + k % 2]).sum::<f32>() < 1e-4)
        .collect();
    Some(Merged { key, values: Arc::new(values), blown, w, h, cfa: r.cfa, wb: r.wb })
}

/// A tile of the frequency merge: 16 samples of one colour each way, overlapping its neighbours by half.
const WT: usize = 16;

/// A frame's moves onto the reference (as [`align`]) from its quads, brought to the reference's
/// exposure by `scale`.
fn line_up(rq: &[f32], m: &Mosaic, scale: f32, qw: usize, qh: usize) -> Moves {
    let (fq, _, _, _) = quads(m, scale);
    let limit = CLIP * scale.min(1.0);
    let rooted = |q: &[f32]| -> Vec<f32> { q.par_iter().map(|v| v.min(limit).sqrt()).collect() };
    align(&rooted(rq), &rooted(&fq), qw, qh)
}

/// An NR set merged as Google's HDR+ merges a burst (Hasinoff et al., SIGGRAPH Asia 2016): each colour
/// plane in tiles of [`WT`]², overlapping by half under a raised-cosine window; per tile and per
/// frequency, a frame counts as far as it differs from the reference by no more than the noise there
/// (a Wiener shrinkage of the difference), so a tile that moved in part still gives the noise reduction
/// of its still frequencies, and nothing is cut at a tile's edge. The noise: variance a·level + b, fitted
/// from how the frames differ in still tiles. Ghosting scales the noise the shrinkage allows (HDR+'s c,
/// 8 by default); Smoothness below 0 weighs the other frames less.
fn wiener(set: &Set, p: Params, key: (Vec<PathBuf>, i16, i16), r: Mosaic, read: &(dyn Fn(usize) -> Option<Mosaic> + Sync)) -> Merged {
    use rustfft::{FftPlanner, num_complex::Complex};
    let (w, h) = (r.w & !1, r.h & !1);
    let (qw, qh) = (w / 2, h / 2);
    let (rq, _, _, _) = quads(&r, 1.0);
    let others = 1.0 + p.smooth.min(0) as f32 / 100.0;
    let c = 8.0 * 2f32.powf(-(p.ghost as f32) / 50.0);
    let mut planner = FftPlanner::<f32>::new();
    let (fwd, inv) = (planner.plan_fft_forward(WT), planner.plan_fft_inverse(WT));
    let win: Vec<f32> = (0..WT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / WT as f32).cos()).collect();
    let win2: f32 = win.iter().map(|a| win.iter().map(|b| (a * b) * (a * b)).sum::<f32>()).sum();
    let fft2 = |t: &mut [Complex<f32>], f: &dyn rustfft::Fft<f32>| {
        for row in t.chunks_mut(WT) {
            f.process(row);
        }
        let mut col = [Complex::default(); WT];
        for x in 0..WT {
            for y in 0..WT {
                col[y] = t[y * WT + x];
            }
            f.process(&mut col);
            for y in 0..WT {
                t[y * WT + x] = col[y];
            }
        }
    };
    // Each colour plane of the reference (quads' positions (px, py)).
    let plane = |m: &Mosaic, px: usize, py: usize| -> Vec<f32> {
        (0..qw * qh).into_par_iter().map(|q| level(m, 2 * (q % qw) + px, 2 * (q / qw) + py)).collect()
    };
    let refs: Vec<Vec<f32>> = (0..4).map(|k| plane(&r, k % 2, k / 2)).collect();
    let mut corr: Vec<Vec<f32>> = vec![vec![0.0; qw * qh]; 4];
    let origins = |n: usize| -> Vec<isize> { (-(WT as isize / 2)..n as isize).step_by(WT / 2).collect() };
    let (ox, oy) = (origins(qw), origins(qh));
    let clamp = |v: isize, n: usize| v.clamp(0, n as isize - 1) as usize;
    let mut noise: Option<(f32, f32)> = None;
    let mut used = 1usize;
    for (i, f) in set.frames.iter().enumerate() {
        if i == set.reference || others <= 0.0 {
            continue;
        }
        let Some(m) = read(i).filter(|m| !m.rgb && (m.w & !1, m.h & !1) == (w, h) && m.cfa == r.cfa) else {
            tracing::warn!("merge: {} isn't a frame of the same size and pattern: left out", f.display());
            continue;
        };
        let (shifts, parts, tw, _) = line_up(&rq, &m, 1.0, qw, qh);
        // The frame's planes lined up on the reference (the reference's own value where it falls outside).
        let at = |px: usize, py: usize, qx: usize, qy: usize| -> f32 {
            let t = (qy / TILE) * tw + qx / TILE;
            let ((dx, dy), (fx, fy)) = (shifts[t], parts[t]);
            let (sx, sy) = (qx as f32 + dx as f32 + fx, qy as f32 + dy as f32 + fy);
            let (x0, y0) = (sx.floor(), sy.floor());
            if x0 < 0.0 || y0 < 0.0 || x0 as usize + 1 >= qw || y0 as usize + 1 >= qh {
                return refs[py * 2 + px][qy * qw + qx];
            }
            let (ax, ay, x0, y0) = (sx - x0, sy - y0, x0 as usize, y0 as usize);
            let v = |x: usize, y: usize| level(&m, 2 * x + px, 2 * y + py);
            (v(x0, y0) * (1.0 - ax) + v(x0 + 1, y0) * ax) * (1.0 - ay) + (v(x0, y0 + 1) * (1.0 - ax) + v(x0 + 1, y0 + 1) * ax) * ay
        };
        let aligned: Vec<Vec<f32>> =
            (0..4).map(|k| (0..qw * qh).into_par_iter().map(|q| at(k % 2, k / 2, q % qw, q / qw)).collect()).collect();
        // The noise, from the first frame: per tile of a green plane, its level and half the variance of
        // its difference from the reference; per band of level the median (most tiles held still); a line.
        let (a, b) = *noise.get_or_insert_with(|| {
            let g = (0..4).find(|&k| r.cfa[k / 2][k % 2] == 1).unwrap_or(1);
            let tiles: Vec<(f32, f32)> = (0..(qh / WT) * (qw / WT))
                .into_par_iter()
                .map(|t| {
                    let (tx, ty) = (t % (qw / WT) * WT, t / (qw / WT) * WT);
                    let (mut s, mut d, mut d2) = (0f64, 0f64, 0f64);
                    for y in ty..ty + WT {
                        for x in tx..tx + WT {
                            let (rv, zv) = (refs[g][y * qw + x] as f64, aligned[g][y * qw + x] as f64);
                            s += rv;
                            d += rv - zv;
                            d2 += (rv - zv) * (rv - zv);
                        }
                    }
                    let n = (WT * WT) as f64;
                    ((s / n) as f32, ((d2 / n - (d / n).powi(2)) / 2.0) as f32)
                })
                .collect();
            let mut bands: Vec<Vec<f32>> = vec![vec![]; 24];
            for (l, v) in &tiles {
                if *l < CLIP {
                    bands[((l.max(0.0).sqrt() * 24.0) as usize).min(23)].push(*v);
                }
            }
            let pts: Vec<(f32, f32)> = bands
                .iter()
                .enumerate()
                .filter(|(_, b)| b.len() >= 30)
                .filter_map(|(k, b)| Some((((k as f32 + 0.5) / 24.0).powi(2), median(b.clone())?)))
                .collect();
            let n = pts.len() as f32;
            let (mx, my) = (pts.iter().map(|p| p.0).sum::<f32>() / n, pts.iter().map(|p| p.1).sum::<f32>() / n);
            let sxx: f32 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
            let a = if sxx > 0.0 { pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f32>() / sxx } else { 0.0 };
            let (a, b) = (a.max(1e-7), (my - a.max(1e-7) * mx).max(1e-9));
            tracing::debug!("merge: noise variance {a:.2e}·level + {b:.2e} (from {} bands)", pts.len());
            if pts.is_empty() { (1e-5, 1e-6) } else { (a, b) }
        });
        // Per plane: every tile's correction (the frame's difference, kept where it's within the noise),
        // then laid together.
        for k in 0..4 {
            let (rp, zp) = (&refs[k], &aligned[k]);
            let tiles: Vec<(usize, Vec<f32>)> = oy
                .par_iter()
                .flat_map_iter(|&ty| ox.iter().map(move |&tx| (tx, ty)))
                .map(|(tx, ty)| {
                    let (mut rt, mut zt) = (vec![Complex::default(); WT * WT], vec![Complex::default(); WT * WT]);
                    let mut mean = 0.0;
                    for y in 0..WT {
                        for x in 0..WT {
                            let q = clamp(ty + y as isize, qh) * qw + clamp(tx + x as isize, qw);
                            let wv = win[x] * win[y];
                            rt[y * WT + x] = Complex::new(rp[q] * wv, 0.0);
                            zt[y * WT + x] = Complex::new(zp[q] * wv, 0.0);
                            mean += rp[q];
                        }
                    }
                    let var = (a * (mean / (WT * WT) as f32).max(0.0) + b) * win2;
                    fft2(&mut rt, fwd.as_ref());
                    fft2(&mut zt, fwd.as_ref());
                    // The correction Z − R where it's noise, nothing where the frame differs for real.
                    for (zv, rv) in zt.iter_mut().zip(&rt) {
                        let d = *rv - *zv;
                        let d2 = d.norm_sqr();
                        let keep = d2 / (d2 + c * var);
                        *zv = -d * (1.0 - keep);
                    }
                    fft2(&mut zt, inv.as_ref());
                    let o = (ty + WT as isize / 2) as usize * (qw + WT) + (tx + WT as isize / 2) as usize;
                    (o, zt.iter().map(|v| v.re / (WT * WT) as f32).collect())
                })
                .collect();
            let cp = &mut corr[k];
            for (o, t) in tiles {
                let (tx, ty) = ((o % (qw + WT)) as isize - WT as isize / 2, (o / (qw + WT)) as isize - WT as isize / 2);
                for y in 0..WT {
                    let yy = ty + y as isize;
                    if yy < 0 || yy >= qh as isize {
                        continue;
                    }
                    for x in 0..WT {
                        let xx = tx + x as isize;
                        if xx >= 0 && xx < qw as isize {
                            cp[yy as usize * qw + xx as usize] += t[y * WT + x];
                        }
                    }
                }
            }
        }
        used += 1;
        tracing::debug!("merge: {} merged", f.display());
    }
    // The reference plus the frames' mean correction, back into one mosaic.
    let share = others / used as f32;
    let mut values = vec![0f32; w * h];
    values.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let (py, qy) = (y % 2, y / 2);
        for (x, v) in row.iter_mut().enumerate() {
            let (k, q) = (py * 2 + x % 2, qy * qw + x / 2);
            *v = (refs[k][q] + share * corr[k][q]).max(0.0);
        }
    });
    Merged { key, values: Arc::new(values), blown: vec![false; qw * qh], w, h, cfa: r.cfa, wb: r.wb }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let mid = v.len() / 2;
    Some(*v.select_nth_unstable_by(mid, f32::total_cmp).1)
}

/// A merged set toned for the develop.
pub struct Toned {
    pub mosaic: Mosaic,
    /// Per quad (`qw` × `qh`), how much brighter an HDR rendition may show it than the SDR picture
    /// (≥ 1): what the tone map brought down, given back up to [`super::fit::HDR_STOPS`].
    pub restore: Vec<f32>,
    pub qw: usize,
    pub qh: usize,
}

/// The merged set as a mosaic for the develop: an HDR set's range brought into the picture by the
/// local tone map, per quad (one gain for its four samples, so colours keep their hue).
pub fn mosaic(set: &Set, p: Params, level_for: &(dyn Fn(f32) -> f32 + Sync)) -> Option<Toned> {
    Some(mosaic_of(set, &*merged(set, p)?, p, level_for))
}

/// `level_for`: the level the develop shows at a display value (0…1), the camera match's curve read
/// backwards.
fn mosaic_of(set: &Set, m: &Merged, p: Params, level_for: &(dyn Fn(f32) -> f32 + Sync)) -> Toned {
    let (w, h) = (m.w, m.h);
    let (qw, qh) = (w / 2, h / 2);
    let v = &m.values;
    let hdr = set.kind == Kind::Hdr;
    // Each quad's colour, white balanced: its red, its greens' mean, its blue.
    let colour = |qx: usize, qy: usize| -> [f32; 3] {
        let (mut c, mut n) = ([0f32; 3], [0f32; 3]);
        for k in 0..4 {
            let (x, y) = (2 * qx + k % 2, 2 * qy + k / 2);
            let ch = m.cfa[y & 1][x & 1] as usize;
            c[ch] += v[y * w + x] * m.wb[ch];
            n[ch] += 1.0;
        }
        [0, 1, 2].map(|i| if n[i] > 0.0 { c[i] / n[i] } else { 0.0 })
    };
    let luma = |c: [f32; 3]| (c[0] + 2.0 * c[1] + c[2]) / 4.0;
    let cols: Vec<[f32; 3]> = (0..qw * qh).into_par_iter().map(|q| colour(q % qw, q / qw)).collect();
    // The brightest the set holds (99.5th percentile of the rows' brightest, so a few hot pixels don't
    // set it); what every frame clipped is at least that bright.
    let top = if hdr {
        let mut maxes: Vec<f32> = (0..qh)
            .into_par_iter()
            .map(|qy| (0..qw).filter(|&qx| !m.blown[qy * qw + qx]).map(|qx| luma(cols[qy * qw + qx])).fold(0.0, f32::max))
            .collect();
        maxes.sort_by(f32::total_cmp);
        maxes[(maxes.len() as f32 * 0.995) as usize].max(1.0)
    } else {
        1.0
    };
    // The tone map, as Lightroom tones an HDR merge: first Shadows and Highlights as LightCraft's local
    // Laplacian filter (`craft-develop`'s Camera Raw Shadows/Highlights, Paris et al. 2011: what is
    // brighter than its surroundings comes down, what is darker comes up, detail and edges kept, no
    // halo), then a global curve on each pixel's own brightness (it can't halo either) so the brightest
    // the set holds lands under white. Aimed in display terms through the camera's curve (a frame
    // exposed for the room shows much of the sensor's range near white):
    // - Amount (the Highlights slider, 0…1, ½ by default): Highlights −100·Amount, and past where the
    //   picture is at 0.62 the rest compressed so the brightest lands at 0.93 of white at Amount 0 down
    //   to 0.70 at 1; 0 clips as the reference frame did.
    // - Shadows (0…1, ½ by default): Shadows +100·Shadows (0: as the reference exposed).
    let amount = ((p.highlights as f32 + 100.0) / 200.0).clamp(0.0, 1.0);
    let shadows = ((p.shadows as f32 + 100.0) / 200.0).clamp(0.0, 1.0);
    let squeeze_on = amount > 0.0 && top > 1.0;
    let tone = hdr && (squeeze_on || shadows > 0.0);
    let lin: Vec<f32> = (0..qw * qh).into_par_iter().map(|q| if m.blown[q] { top } else { luma(cols[q]) }.max(1e-5)).collect();
    // Per quad: the tone map's gain, and the part of it that brought highlights down.
    let (gain, down): (Vec<f32>, Vec<f32>) = if tone {
        let local = local_tone(&lin, qw, qh, 100.0 * shadows, if squeeze_on { -100.0 * amount } else { 0.0 });
        let lv = |d: f32| level_for(d).max(1e-4).log2();
        let pivot = lv(0.62);
        let mut after: Vec<f32> = lin.iter().zip(&local).map(|(l, g)| l * g).collect();
        let peak = {
            let n = after.len();
            let i = ((n as f32 * 0.9995) as usize).min(n - 1);
            *after.select_nth_unstable_by(i, f32::total_cmp).1
        }
        .max(1e-4)
        .log2();
        let target = lv(0.93 - 0.23 * amount);
        // A smooth knee: compressed by `k` past the pivot, eased in over a stop either side of it.
        let k = if peak > pivot { ((target - pivot) / (peak - pivot)).clamp(0.05, 1.0) } else { 1.0 };
        let squeeze = |l: f32| {
            let t = l - pivot;
            if !squeeze_on || t <= -1.0 {
                return 0.0;
            }
            let soft = if t < 1.0 { (t + 1.0).powi(2) / 4.0 } else { t };
            -soft * (1.0 - k)
        };
        lin.par_iter()
            .zip(&local)
            .map(|(&l, &g)| {
                let sq = squeeze((l * g).max(1e-5).log2()).exp2();
                // What the filter brought down, less the fifth of a stop it moves everything to keep
                // the darkest where it was: only highlights come back on an HDR screen.
                (g * sq, (g.max(1e-6).log2() + 0.2).min(0.0).exp2() * sq)
            })
            .unzip()
    } else {
        (vec![1.0; qw * qh], vec![1.0; qw * qh])
    };
    let restore: Vec<f32> = down.par_iter().map(|d| (1.0 / d.max(1e-3)).min(super::fit::HDR_STOPS.exp2()).powf(0.8)).collect();
    let mut data = vec![0u16; w * h];
    data.par_chunks_mut(2 * w).enumerate().for_each(|(qy, rows)| {
        let y = 2 * qy;
        for qx in 0..qw {
            let x = 2 * qx;
            let q = qy * qw + qx;
            let c = cols[q];
            let blown = hdr && m.blown[q];
            let mut out = if blown { [top; 3] } else { c };
            if tone {
                // The colour of what was past the reference's white fades towards neutral as it is (the
                // camera's shoulder does the same: light it clipped comes in near white, not as a colour
                // the camera never showed).
                let l = luma(out);
                let fade = if top > 1.0 { 1.0 - ((l - 1.0) / (top - 1.0)).clamp(0.0, 1.0).sqrt() } else { 1.0 };
                out = out.map(|v| (l + (v - l) * fade) * gain[q]);
            } else if hdr {
                out = out.map(|v| v.min(1.0));
            }
            for k in 0..4 {
                let (xx, yy) = (x + k % 2, y + k / 2);
                let ch = m.cfa[yy & 1][xx & 1] as usize;
                let level = if blown || !hdr {
                    if blown { out[ch] / m.wb[ch] } else { v[yy * w + xx] }
                } else if c[ch] > 0.0 {
                    v[yy * w + xx] * out[ch] / c[ch]
                } else {
                    v[yy * w + xx]
                };
                rows[(yy - y) * w + xx] = (level.min(1.0) * 65535.0).round().clamp(0.0, 65535.0) as u16;
            }
        }
    });
    let mosaic = Mosaic { data, stride: w, ox: 0, oy: 0, w, h, black: [[0.0; 2]; 2], white: 65535.0, cfa: m.cfa, wb: m.wb, rgb: false };
    Toned { mosaic, restore, qw, qh }
}

/// The gain LightCraft's Shadows and Highlights (Camera Raw's local Laplacian filter, −100…100) give
/// each of `w`×`h` scene-linear brightnesses (values past 1 kept: the filter works on log brightness).
fn local_tone(lin: &[f32], w: usize, h: usize, shadows: f32, highlights: f32) -> Vec<f32> {
    use craft_develop::camera_raw::{CameraRaw, DevelopInputs, develop};
    let mut px: Vec<[f32; 4]> = lin.iter().map(|&l| [l, l, l, 1.0]).collect();
    let mut cr = CameraRaw::default();
    cr.shadows = shadows;
    cr.highlights = highlights;
    let inputs = DevelopInputs { encoding_gamma: 1.0, ..Default::default() };
    develop(&mut px, w, h, &cr, &inputs, true);
    px.iter().zip(lin).map(|(o, &l)| (o[1] / l.max(1e-6)).max(0.0)).collect()
}

/// A box mean of `a` (`w`×`h`) over (2r+1)² by an integral image, clipped at the edges.
fn box_mean(a: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut sat = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0f64;
        for x in 0..w {
            row += a[y * w + x] as f64;
            sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
        }
    }
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let (x0, y0, x1, y1) = (x.saturating_sub(r), y.saturating_sub(r), (x + r + 1).min(w), (y + r + 1).min(h));
            let s = sat[y1 * (w + 1) + x1] - sat[y0 * (w + 1) + x1] - sat[y1 * (w + 1) + x0] + sat[y0 * (w + 1) + x0];
            (s / ((x1 - x0) * (y1 - y0)) as f64) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth scene with detail, `w`×`h` levelled (0…1, may pass 1 for an HDR scene), shifted by
    /// (dx, dy) px.
    fn scene(x: f32, y: f32) -> f32 {
        // Value noise (nothing repeats) at two scales, and a bright light.
        let cell = |x: f32, y: f32, s: f32, seed: u32| {
            let (cx, cy) = ((x / s).floor(), (y / s).floor());
            let (fx, fy) = (x / s - cx, y / s - cy);
            let v = |i: f32, j: f32| (noise(((cx + i) as i64 * 7919 + (cy + j) as i64 * 104729).unsigned_abs() as usize, seed) + 1.0) / 2.0;
            let top = v(0.0, 0.0) * (1.0 - fx) + v(1.0, 0.0) * fx;
            let bottom = v(0.0, 1.0) * (1.0 - fx) + v(1.0, 1.0) * fx;
            top * (1.0 - fy) + bottom * fy
        };
        0.05 + 0.3 * cell(x, y, 23.0, 5) + 0.15 * cell(x, y, 7.0, 9) + if (x - 300.0).hypot(y - 200.0) < 30.0 { 2.5 } else { 0.0 }
    }

    fn noise(i: usize, seed: u32) -> f32 {
        let mut s = (i as u32).wrapping_mul(2654435761) ^ seed.wrapping_mul(97);
        s ^= s >> 13;
        s = s.wrapping_mul(1274126177);
        ((s >> 8) as f32 / (1 << 24) as f32 - 0.5) * 2.0
    }

    fn frame(w: usize, h: usize, dx: f32, dy: f32, gain: f32, sigma: f32, seed: u32) -> Mosaic {
        let (black, white) = (512.0f32, 16383.0f32);
        let data = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 - dx, (i / w) as f32 - dy);
                let v = (scene(x, y) * gain + sigma * noise(i, seed)).clamp(0.0, 1.0);
                (black + v * (white - black)).round() as u16
            })
            .collect();
        Mosaic { data, stride: w, ox: 0, oy: 0, w, h, black: [[black; 2]; 2], white, cfa: [[0, 1], [1, 2]], wb: [1.0; 3], rgb: false }
    }

    #[test]
    fn lines_up_moved_frames() {
        let (w, h) = (1024, 768);
        let a = frame(w, h, 0.0, 0.0, 0.3, 0.0, 1);
        let b = frame(w, h, 6.0, -4.0, 0.3, 0.0, 2);
        let (qa, _, qw, qh) = quads(&a, 1.0);
        let (qb, _, _, _) = quads(&b, 1.0);
        let r = |q: &[f32]| q.iter().map(|v| v.sqrt()).collect::<Vec<_>>();
        let (s, _, _, _) = align(&r(&qa), &r(&qb), qw, qh);
        let right = s.iter().filter(|&&d| d == (3, -2)).count();
        assert!(right * 10 >= s.len() * 9, "most tiles find the move (3, −2) quads: {right} of {}: {:?}", s.len(), &s[..8]);
    }

    /// Four frames of one scene, each moved a little and noisy: the merge has about half the noise of one.
    #[test]
    fn nr_halves_the_noise() {
        let (w, h) = (512, 384);
        let moves = [(0.0, 0.0), (4.0, 2.0), (-2.0, 6.0), (6.0, -4.0)];
        let set =
            Set { kind: Kind::Nr, frames: (0..4).map(|i| PathBuf::from(format!("f{i}"))).collect(), reference: 0, stops: vec![0.0; 4] };
        let read = |i: usize| Some(frame(w, h, moves[i].0, moves[i].1, 0.5, 0.04, i as u32 + 1));
        let m = combine(&set, Params::default(), (vec![], 0, 0), &read).unwrap();
        let one = Params { smooth: -100, ..Default::default() };
        let alone = combine(&set, one, (vec![], 0, 0), &read).unwrap();
        // The error against the clean scene, away from the edges and the light.
        let err = |v: &[f32]| {
            let mut s = 0f64;
            let mut n = 0;
            for y in 40..h - 40 {
                for x in 40..w - 40 {
                    if (x as f32 - 300.0).hypot(y as f32 - 200.0) > 40.0 {
                        let d = v[y * w + x] - (scene(x as f32, y as f32) * 0.5).min(1.0);
                        s += (d * d) as f64;
                        n += 1;
                    }
                }
            }
            (s / n as f64).sqrt()
        };
        let (a, b) = (err(&alone.values), err(&m.values));
        assert!(b < a * 0.65, "merged {b:.4} against one frame's {a:.4}");
    }

    /// Something that moved between frames (a bright block in a new place each frame) leaves no ghost:
    /// where it was in another frame the merge stays the reference's.
    #[test]
    fn nr_leaves_no_ghost() {
        let (w, h) = (512, 384);
        let set =
            Set { kind: Kind::Nr, frames: (0..4).map(|i| PathBuf::from(format!("f{i}"))).collect(), reference: 0, stops: vec![0.0; 4] };
        let read = |i: usize| {
            let mut m = frame(w, h, 0.0, 0.0, 0.5, 0.01, i as u32 + 1);
            for y in 100..140 {
                for x in 100 + 60 * i..140 + 60 * i {
                    m.data[y * w + x] = 14000;
                }
            }
            Some(m)
        };
        let m = combine(&set, Params::default(), (vec![], 0, 0), &read).unwrap();
        // Where the block was in frames 1–3, the scene (the reference), not a quarter of the block.
        for i in 1..4 {
            let (x, y) = (120 + 60 * i, 120);
            let want = scene(x as f32, y as f32) * 0.5;
            assert!((m.values[y * w + x] - want).abs() < 0.06, "frame {i}'s block left a ghost: {} vs {want}", m.values[y * w + x]);
        }
    }

    /// An exposure-stepped set: what the reference clipped comes from the darker frame, at its level.
    #[test]
    fn hdr_takes_the_light_the_reference_clipped() {
        let (w, h) = (512, 384);
        let set = Set {
            kind: Kind::Hdr,
            frames: (0..3).map(|i| PathBuf::from(format!("f{i}"))).collect(),
            reference: 1,
            stops: vec![-2.0, 0.0, 2.0],
        };
        let gains = [0.25f32, 1.0, 4.0];
        let read = |i: usize| Some(frame(w, h, 0.0, 0.0, 0.5 * gains[i], 0.0, i as u32 + 1));
        let m = combine(&set, Params::default(), (vec![], 0, 0), &read).unwrap();
        // The light: 2.5 × 0.5 above the reference's white, caught by the darker frame.
        let light = m.values[200 * w + 300];
        assert!((light - (scene(300.0, 200.0) * 0.5)).abs() < 0.05, "the light at its level: {light}");
        assert!(!m.blown[100 * (w / 2) + 150], "caught, not blown");
        // Elsewhere the scene as it is.
        let shade = m.values[50 * w + 50];
        assert!((shade - scene(50.0, 50.0) * 0.5).abs() < 0.01, "the shade: {shade}");
        let t = mosaic_of(&set, &m, Params::default(), &|d| d);
        // What was brought down comes back on an HDR screen; the shade isn't touched.
        assert!(t.restore[100 * t.qw + 150] > 1.2, "the light restored on HDR: {}", t.restore[100 * t.qw + 150]);
        assert!((t.restore[25 * t.qw + 25] - 1.0).abs() < 1e-3, "the shade not: {}", t.restore[25 * t.qw + 25]);
        let toned = t.mosaic;
        let lit = toned.data[200 * w + 300] as f32 / 65535.0;
        assert!(lit < 0.86 && lit > 0.6, "brought down into the picture: {lit}");
        // Amount at its least: clipped as the reference frame did.
        let none = mosaic_of(&set, &m, Params { highlights: -100, shadows: -100, ..Default::default() }, &|d| d).mosaic;
        assert_eq!(none.data[200 * w + 300], 65535, "clipped");
    }

    #[test]
    fn params_round_trip() {
        let p = Params { ghost: 20, smooth: -40, highlights: 100, shadows: -7 };
        assert_eq!(Params::parse(&p.query()), Some(p));
        assert_eq!(Params::parse("1,2,3"), None);
        assert_eq!(Params::parse("999,0,0,0").unwrap().ghost, 100);
    }

    #[test]
    fn roll_and_median() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![]), None);
    }

    /// The owner's set (`SHOTSEER_MERGE_PROBE=<frame>`): the merged colour of a region, white balanced.
    #[test]
    #[ignore]
    fn probe() {
        let Ok(f) = std::env::var("SHOTSEER_MERGE_PROBE") else { return };
        let set = set_of(Path::new(&f)).unwrap();
        eprintln!("{:?} ref {} stops {:?}", set.kind, set.reference, set.stops);
        let m = mosaic(&set, Params::default(), &|d| d).unwrap().mosaic;
        let mm = merged(&set, Params::default()).unwrap();
        for (name, (x0, y0, x1, y1)) in [("window", (0.78, 0.05, 0.85, 0.25)), ("screen", (0.4, 0.4, 0.5, 0.5))] {
            let mut s = [[0f64; 3]; 2];
            let mut n = [0f64; 3];
            for y in (m.h as f32 * y0) as usize..(m.h as f32 * y1) as usize {
                for x in (m.w as f32 * x0) as usize..(m.w as f32 * x1) as usize {
                    let c = m.cfa[y & 1][x & 1] as usize;
                    s[0][c] += m.data[y * m.w + x] as f64 / 65535.0 * m.wb[c] as f64;
                    s[1][c] += mm.values[y * m.w + x] as f64 * m.wb[c] as f64;
                    n[c] += 1.0;
                }
            }
            eprintln!(
                "{name}: toned {:?} merged {:?}",
                (0..3).map(|c| s[0][c] / n[c]).collect::<Vec<_>>(),
                (0..3).map(|c| s[1][c] / n[c]).collect::<Vec<_>>()
            );
        }
        {
            let y = (m.h / 10) & !1;
            let r0 = sensor::read(&set.frames[set.reference]).unwrap();
            for xi in (55..96).step_by(2) {
                let x = (m.w * xi / 100) & !1;
                let q = |d: &dyn Fn(usize, usize) -> f32| {
                    (0..4).map(|k| d(x + k % 2, y + k / 2) * m.wb[m.cfa[(y + k / 2) & 1][(x + k % 2) & 1] as usize]).collect::<Vec<_>>()
                };
                eprintln!(
                    "x {xi}%: ref {:?} merged {:?} toned {:?}",
                    q(&|x, y| level(&r0, x, y)).iter().map(|v| (v * 100.0).round() / 100.0).collect::<Vec<_>>(),
                    q(&|x, y| mm.values[y * m.w + x]).iter().map(|v| (v * 100.0).round() / 100.0).collect::<Vec<_>>(),
                    q(&|x, y| m.data[y * m.w + x] as f32 / 65535.0).iter().map(|v| (v * 100.0).round() / 100.0).collect::<Vec<_>>()
                );
            }
        }
        if let Ok(out) = std::env::var("SHOTSEER_MERGE_MAP") {
            // Where the light came from: red, clipped in every frame (white); green, clipped in the
            // reference and taken from a darker frame; else the reference, grey.
            let r0 = sensor::read(&set.frames[set.reference]).unwrap();
            let (_, rclip, qw, qh) = quads(&r0, 1.0);
            let img = image::RgbImage::from_fn(qw as u32, qh as u32, |qx, qy| {
                let q = qy as usize * qw + qx as usize;
                let g = (mm.values[2 * qy as usize * m.w + 2 * qx as usize + 1].clamp(0.0, 1.0).powf(1.0 / 2.2) * 200.0) as u8;
                if mm.blown[q] {
                    image::Rgb([230, 40, 40])
                } else if rclip[q] {
                    image::Rgb([40, 200, 80])
                } else {
                    image::Rgb([g, g, g])
                }
            });
            image::imageops::resize(&img, 1200, (1200 * qh / qw) as u32, image::imageops::FilterType::Nearest).save(out).unwrap();
        }
        if let Ok(out) = std::env::var("SHOTSEER_MERGE_DUMP") {
            // Quads as pixels, white balanced, a plain gamma: the merge before the develop.
            let (qw, qh) = (m.w / 2, m.h / 2);
            let img = image::RgbImage::from_fn(qw as u32, qh as u32, |qx, qy| {
                let mut c = [0f32; 3];
                let mut n = [0f32; 3];
                for k in 0..4 {
                    let (x, y) = (2 * qx as usize + k % 2, 2 * qy as usize + k / 2);
                    let ch = m.cfa[y & 1][x & 1] as usize;
                    c[ch] += m.data[y * m.w + x] as f32 / 65535.0 * m.wb[ch];
                    n[ch] += 1.0;
                }
                image::Rgb([0, 1, 2].map(|i| ((c[i] / n[i]).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8))
            });
            image::imageops::resize(&img, 1200, (1200 * qh / qw) as u32, image::imageops::FilterType::Triangle).save(out).unwrap();
        }
        for (i, f) in set.frames.iter().enumerate() {
            let r = sensor::read(f).unwrap();
            let mut s = [0f64; 3];
            let mut n = [0f64; 3];
            for y in (r.h as f32 * 0.05) as usize..(r.h as f32 * 0.25) as usize {
                for x in (r.w as f32 * 0.78) as usize..(r.w as f32 * 0.85) as usize {
                    let c = r.cfa[y & 1][x & 1] as usize;
                    s[c] += level(&r, x, y) as f64 * 2f64.powf(-set.stops[i]) * r.wb[c] as f64;
                    n[c] += 1.0;
                }
            }
            eprintln!(
                "frame {i} window {:?} wb {:?} white {} black {:?}",
                (0..3).map(|c| s[c] / n[c]).collect::<Vec<_>>(),
                r.wb,
                r.white,
                r.black
            );
        }
    }

    /// The owner's set (`SHOTSEER_MERGE_CROPS=<frame>,<out.png>,<x>,<y>`): 100% crops of the reference
    /// alone (Smoothness −100) beside the merge, `x`, `y` as shares of the frame.
    #[test]
    #[ignore]
    fn crops() {
        let Ok(a) = std::env::var("SHOTSEER_MERGE_CROPS") else { return };
        let a: Vec<&str> = a.split(',').collect();
        let set = set_of(Path::new(a[0])).unwrap();
        let (fx, fy): (f32, f32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
        let one = super::super::develop_merged(&set, Params { smooth: -100, ..Default::default() }, 16384).unwrap().0;
        let all = super::super::develop_merged(&set, Params::default(), 16384).unwrap().0;
        let (cw, ch) = (700u32, 500u32);
        let (x, y) = ((one.width() as f32 * fx) as u32, (one.height() as f32 * fy) as u32);
        let mut out = image::RgbImage::new(cw * 2 + 10, ch);
        image::imageops::replace(&mut out, &image::imageops::crop_imm(&one, x, y, cw, ch).to_image(), 0, 0);
        image::imageops::replace(&mut out, &image::imageops::crop_imm(&all, x, y, cw, ch).to_image(), cw as i64 + 10, 0);
        out.save(a[1]).unwrap();
    }
}
