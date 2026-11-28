//! "Remove dust": from a body's specks to the spots of one photo's edit, per photo and per day.
//!
//! Each speck is measured again in the photo itself (position, radius, hardness and depth at
//! this aperture, sub-pixel); where the photo can't show it (texture behind it, or too faint to
//! fit) its aperture model predicts it, and dividing it out is still right because a speck is a
//! multiplication whatever is behind it. Specks predicted too faint to matter at this aperture
//! are skipped; opaque ones are healed (`remove::find_heal`).

use super::remove::{HEAL_FROM, find_heal};
use super::{Shot, Speck, Spot, aperture, confirmed, fit_ms, prep};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The spots to take out of one photo (decoded by [`super::load`]), from its body's specks.
pub fn spots_for(shot: &Shot, specks: &[Speck]) -> Vec<Spot> {
    let (w, h) = (shot.img.width() as f32, shot.img.height() as f32);
    let long = w.max(h);
    let n = shot.fnumber.unwrap_or(8.0);
    let p = prep(&shot.img);
    let half = std::sync::OnceLock::new();
    let mut out: Vec<Spot> = vec![];
    for k in specks {
        if !k.line.is_empty() {
            // A hair: measured in this photo, as a chain of dabs, or left alone (no guessing a
            // line's shape where texture hides it).
            let pts: Vec<(f32, f32)> = k.line.iter().map(|q| (q[0] * w, q[1] * h)).collect();
            if let Some(f) = super::line::fit_line(&p, &pts).filter(super::line::confirmed) {
                for (d, a) in f.dabs.iter().zip(&f.a) {
                    let depth = 1.0 - (-a).exp();
                    if depth >= 0.002 {
                        out.push(Spot { x: d.0 / w, y: d.1 / h, r: f.r / long, hard: 1.0, depth, heal: None, auto: true });
                    }
                }
            }
            continue;
        }
        let sure = k.aperture.is_none_or(|m| m.sure_at(n));
        let (pr, pd, ph) = match k.aperture {
            Some(m) => {
                let (r, d) = m.at(n);
                (r, d, m.hard_at(n))
            }
            None => (k.r, k.depth, 1.0),
        };
        let (cx, cy) = (k.x * w, k.y * h);
        let predicted = Spot { x: k.x, y: k.y, r: pr, hard: ph, depth: pd, heal: None, auto: true };
        let mut measured = true;
        let spot = match fit_ms(&p, &half, cx, cy, (pr * long).max(1.0), true) {
            // Seen here: this photo's own measurement (it knows this aperture and lens shift).
            Some(f) if confirmed(&f) && (f.x - cx).hypot(f.y - cy) < (2.0 * pr * long).max(3.0) => {
                Spot { x: f.x / w, y: f.y / h, r: f.r / long, hard: f.hard, depth: f.depth, heal: None, auto: true }
            }
            // Smooth enough to tell, and it isn't there to any visible degree.
            Some(f) if f.depth < aperture::MIN_DEPTH && f.snr < 2.0 && pd < 4.0 * aperture::MIN_DEPTH => continue,
            // Texture or noise hides it: the prediction, where the model is sure of it.
            _ if pd >= aperture::MIN_DEPTH && sure => {
                measured = false;
                predicted
            }
            _ => {
                if debug() {
                    eprintln!(
                        "dust {}: speck {:.3},{:.3} not measurable, not predicted (depth {:.1}%, sure {sure})",
                        shot.name,
                        k.x,
                        k.y,
                        pd * 100.0
                    );
                }
                continue;
            }
        };
        // Whatever it came from, the photo itself must bear it out.
        let v = verify(&shot.img, &spot, measured);
        if debug() {
            eprintln!(
                "dust {}: speck {:.3},{:.3} {} r {:.2}px depth {:.1}% → {}",
                shot.name,
                k.x,
                k.y,
                if measured { "measured" } else { "predicted" },
                spot.r * long,
                spot.depth * 100.0,
                v.map_or("dropped by the check".into(), |s| format!("kept, depth {:.1}%", s.depth * 100.0))
            );
        }
        if let Some(s) = v {
            out.push(s);
        }
    }
    let all = out.clone();
    for s in out.iter_mut().filter(|s| s.depth >= HEAL_FROM) {
        s.heal = find_heal(&shot.img, s, &all);
    }
    out
}

/// `SIFTSHOT_DUST_DEBUG`: say why each spot is placed or not.
fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SIFTSHOT_DUST_DEBUG").is_some())
}

/// Check a spot against the photo before it is used: over its own area, the depth that best
/// explains the photo for this shape (least squares on log luminance against a plane fitted to
/// the ring 2.5–4.5 radii out), allowing 1.5 px of shift and four edge hardnesses. A
/// prediction is kept, as predicted, only when the photo looks more like it than like nothing
/// (fitted depth at least half the predicted one); in texture too noisy to tell, that is a fair
/// coin either way, and texture hides what it gets wrong. Dividing it out must lower the
/// deviation from the background. So a "speck" that isn't in this photo
/// (a false positive from texture, a misplaced prediction) is never divided out into a bright
/// blot, and an over-estimate can't become a bright dot. A measured spot keeps its own depth.
/// `measured`: the spot was fitted in this photo (its depth stands; only the check applies).
fn verify(img: &image::RgbImage, s: &Spot, measured: bool) -> Option<Spot> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let long = w.max(h);
    let (cx, cy, r) = (s.x * w, s.y * h, (s.r * long).max(0.7));
    let reach = (4.5 * r).max(6.0);
    let (x0, y0) = ((cx - reach).floor().max(0.0) as u32, (cy - reach).floor().max(0.0) as u32);
    let (x1, y1) = ((cx + reach).ceil().min(w - 1.0) as u32, (cy + reach).ceil().min(h - 1.0) as u32);
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return None;
    }
    let lin = |v: u8| super::remove::srgb_to_lin(v as f32 / 255.0);
    let (mut ring, mut core) = (vec![], vec![]);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = img.get_pixel(x, y);
            if p.0.iter().any(|&c| c >= 250) {
                continue;
            }
            let l = (0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2]) + 1e-3).ln();
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let rho = dx.hypot(dy) / r;
            if (2.5..4.5).contains(&rho) {
                ring.push((dx / r, dy / r, l));
            } else if rho < 2.5 {
                core.push((rho, dx / r, dy / r, l));
            }
        }
    }
    if ring.len() < 12 || core.len() < 3 {
        return None;
    }
    // Plane over the ring.
    let (mut m, mut b) = ([[0f64; 3]; 3], [0f64; 3]);
    for &(u, v, l) in &ring {
        let q = [1.0, u as f64, v as f64];
        for i in 0..3 {
            b[i] += q[i] * l as f64;
            for j in 0..3 {
                m[i][j] += q[i] * q[j];
            }
        }
    }
    let co = super::remove::solve3_pub(m, b)?;
    let bg = |u: f32, v: f32| (co[0] + co[1] * u as f64 + co[2] * v as f64) as f32;
    let a_want = -(1.0 - s.depth).ln();
    // The best explanation within 1.5 px of where it's expected (lens corrections move pixels a
    // little) and at any of four hardnesses (wide apertures soften the edge).
    let mut best: Option<(f32, f32, f32, f32, f32, f32)> = None; // after, a, fitted a, ox, oy, hard
    let mut ee = 0f32;
    for &(_, u, v, l) in &core {
        ee += (l - bg(u, v)).powi(2);
    }
    for hard in [s.hard, 1.0, 2.0, 4.0] {
        for iy in -3..=3 {
            for ix in -3..=3 {
                let (ox, oy) = (ix as f32 * 0.5 / r, iy as f32 * 0.5 / r);
                let (mut pe, mut pp) = (0f32, 0f32);
                for &(_, u, v, l) in &core {
                    let p = super::profile((u - ox).hypot(v - oy), hard);
                    pe += p * (l - bg(u, v));
                    pp += p * p;
                }
                if pp <= 0.0 {
                    continue;
                }
                let fitted = -pe / pp;
                let a = fitted.min(1.25 * a_want);
                let after = ee + 2.0 * a * pe + a * a * pp;
                if best.is_none_or(|b| after < b.0) {
                    best = Some((after, a, fitted, ox * r, oy * r, hard));
                }
            }
        }
    }
    let (after, a, fitted, _, _, _) = best?;
    if a <= 0.0 || after >= ee || (!measured && fitted < 0.5 * a_want) {
        return None;
    }
    if measured {
        return Some(*s);
    }
    // Accepted: the prediction as it is (fitting its place, edge or depth to the photo here
    // would fit the texture instead).
    Some(*s)
}

/// The specks of the body that took `photo`, from its day's analysis (cached in the library,
/// or `state`), or else the body's specks known from other days.
pub fn specks_of(photo: &Path, state: Option<&Path>) -> Result<Vec<Speck>> {
    let dir = photo.parent().context("no folder")?;
    let d = super::day(dir, state, true)?;
    let body = super::body_of(photo);
    let found = d.bodies.iter().find(|b| b.body == body).map(|b| b.specks.clone()).unwrap_or_default();
    if !found.is_empty() {
        return Ok(found);
    }
    let st = super::cache_path(dir, state).and_then(|c| Some(c.parent()?.parent()?.to_path_buf()));
    let day_name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(st.map(|s| super::body::seeds(&s, &body, &day_name)).unwrap_or_default())
}

/// Spots for one photo, not saved.
pub fn photo_spots(photo: &Path, specks: &[Speck]) -> Option<Vec<Spot>> {
    let shot = super::load(photo)?;
    Some(spots_for(&shot, specks))
}

/// Put `spots` into an edit, replacing the ones an earlier "Remove dust" placed and keeping
/// those placed by hand.
pub fn merge_into(e: &crate::develop::Edit, spots: &[Spot]) -> crate::develop::Edit {
    let mut e = e.clone();
    e.spots.retain(|s| !s.auto);
    e.spots.extend(spots.iter().copied());
    e
}

/// The file a shot's edit is kept under: the app edits what it shows, the JPEG twin of a RAW
/// when there is one (`browse::Shot::view`), else the file itself.
pub fn edit_file(photo: &Path) -> PathBuf {
    use crate::media::{Kind, classify};
    if classify(photo) == Some(Kind::Raw)
        && let (Some(dir), Some(stem)) = (photo.parent(), photo.file_stem())
        && let Some(twin) = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|q| q.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(stem)) && classify(q) == Some(Kind::Jpeg))
    {
        return twin;
    }
    photo.to_path_buf()
}

/// One photo done.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct Removed {
    pub photo: PathBuf,
    pub spots: usize,
    pub healed: usize,
}

/// "Remove dust" on one photo of a library: find its spots and save them in its edit.
pub fn remove_photo(photo: &Path, state: Option<&Path>) -> Result<Removed> {
    let specks = specks_of(photo, state)?;
    let spots = photo_spots(photo, &specks).context("could not read the photo")?;
    let e = merge_into(&crate::develop::edit_for(photo), &spots);
    crate::develop::save_edit(photo, &e)?;
    Ok(Removed { photo: photo.to_path_buf(), spots: spots.len(), healed: spots.iter().filter(|s| s.heal.is_some()).count() })
}

/// "Remove dust" on every photo of a day folder (one analysis, then the photos in parallel;
/// edits are saved one at a time). `progress(done, total)` after each photo.
pub fn remove_day(dir: &Path, state: Option<&Path>, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Vec<Removed>> {
    use rayon::prelude::*;
    let d = super::day(dir, state, true)?;
    let photos = super::photos_in(dir);
    let done = std::sync::atomic::AtomicUsize::new(0);
    // A few photos at a time (each holds its half-size pixels and planes while measured).
    let par = std::env::var("SIFTSHOT_DUST_PAR").ok().and_then(|v| v.parse().ok()).unwrap_or(4usize).clamp(1, 32);
    let planned: Vec<(PathBuf, Vec<Spot>)> = photos
        .chunks(par)
        .flat_map(|chunk| {
            chunk
                .par_iter()
                .filter_map(|p| {
                    let body = super::body_of(p);
                    let specks = d.bodies.iter().find(|b| b.body == body).map(|b| b.specks.clone()).unwrap_or_default();
                    let spots = if specks.is_empty() { Some(vec![]) } else { photo_spots(p, &specks) };
                    progress(done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1, photos.len());
                    Some((p.clone(), spots?))
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut out = vec![];
    for (p, spots) in planned {
        let p = edit_file(&p);
        let old = crate::develop::edit_for(&p);
        // Nothing found and nothing placed before: leave the edit alone.
        if spots.is_empty() && !old.spots.iter().any(|s| s.auto) {
            continue;
        }
        crate::develop::save_edit(&p, &merge_into(&old, &spots))?;
        out.push(Removed { photo: p, spots: spots.len(), healed: spots.iter().filter(|s| s.heal.is_some()).count() });
    }
    Ok(out)
}

// ---------- what the viewer shows ----------

/// A speck as one photo shows it, for the "Visualize spots" overlay: upright fractions, radius of
/// the long edge (at this photo's aperture).
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct ViewSpeck {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub depth: f32,
    /// Confirmed in this very photo (else predicted from the day's map).
    pub seen: bool,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct PhotoDust {
    /// EXIF orientation: what the preview needs to place the edit's (sensor) spots.
    pub orientation: u16,
    pub specks: Vec<ViewSpeck>,
}

/// The day's specks on one photo, without measuring it again (the day's analysis, cached).
pub fn photo_view(photo: &Path, state: Option<&Path>) -> Result<PhotoDust> {
    let meta = crate::media::read_meta(photo);
    let o = meta.as_ref().map(|m| m.orientation).unwrap_or(1);
    let n = meta.as_ref().and_then(|m| m.aperture).map(|f| f as f32).unwrap_or(8.0);
    let name = photo.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let specks = specks_of(photo, state)?
        .iter()
        .filter_map(|k| {
            let hit = k.hits.iter().find(|h| h.photo == name);
            let (r, depth) = match (hit, k.aperture) {
                (Some(h), _) => (h.r, h.depth),
                (None, Some(m)) => m.at(n),
                (None, None) => (k.r, k.depth),
            };
            if hit.is_none() && depth < aperture::MIN_DEPTH {
                return None;
            }
            let (x, y) = super::to_upright(k.x, k.y, o);
            Some(ViewSpeck { x, y, r, depth, seen: hit.is_some() })
        })
        .collect();
    Ok(PhotoDust { orientation: o, specks })
}

/// A day's dust for the day view's Dust filter: the photos where a speck shows.
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct DaySummary {
    /// Specks found (all bodies).
    pub specks: usize,
    /// File names of the photos showing at least one, with how many.
    pub photos: Vec<(String, usize)>,
}

pub fn day_summary(dir: &Path, state: Option<&Path>) -> Result<DaySummary> {
    let d = super::day(dir, state, true)?;
    let mut count: std::collections::BTreeMap<String, usize> = Default::default();
    for k in d.bodies.iter().flat_map(|b| &b.specks) {
        for h in &k.hits {
            *count.entry(h.photo.clone()).or_default() += 1;
        }
    }
    Ok(DaySummary { specks: d.bodies.iter().map(|b| b.specks.len()).sum(), photos: count.into_iter().collect() })
}

#[cfg(test)]
mod tests {
    use super::super::synth::{Residual, Truth, residual, scene};
    use super::super::{analyse, remove};
    use super::*;

    const W: u32 = 900;
    const H: u32 = 600;

    /// Speck on the sensor: (x, y px, dust radius px, blur px at f/1, depth at f/8), as dustbench.
    const SENSOR: [(f32, f32, f32, f32, f32); 5] = [
        (150.3, 100.2, 0.8, 22.0, 0.25),
        (420.6, 160.1, 1.0, 48.0, 0.08),
        (700.2, 90.7, 1.5, 90.0, 0.05),
        (300.0, 230.4, 0.5, 14.0, 0.15),
        (790.4, 150.0, 2.0, 140.0, 0.03),
    ];

    fn truth(n: f32) -> Vec<Truth> {
        SENSOR
            .iter()
            .map(|&(x, y, a0, k, d8)| {
                let r8 = (a0 * a0 + (k / 8.0).powi(2)).sqrt();
                let r = (a0 * a0 + (k / n).powi(2)).sqrt();
                let a = -(1.0 - d8).ln() * r8 * r8 / (r * r);
                Truth { x, y, r, depth: 1.0 - (-a).exp(), hard: 1.0 }
            })
            .collect()
    }

    fn day(fnums: &[f32]) -> Vec<Speck> {
        // Rendered once, not once per read: the analysis reads each photo twice (stack, then
        // measure), and the same seed gives the same picture.
        let imgs: Vec<image::RgbImage> = (0..fnums.len()).map(|i| scene(W, H, i as u64 + 100, &truth(fnums[i]), 0.55)).collect();
        analyse(fnums.len(), |i| {
            Some(Shot {
                name: format!("p{i}"),
                img: imgs[i].clone(),
                orientation: if i % 3 == 0 { 6 } else { 1 },
                fnumber: Some(fnums[i]),
                taken: Some(i as i64 * 60),
            })
        })
    }

    fn removed(seed: u64, n: f32, specks: &[Speck]) -> (Vec<(Truth, Residual, Residual)>, Vec<Spot>) {
        let t = truth(n);
        let dusty = scene(W, H, seed, &t, 0.55);
        let clean = scene(W, H, seed, &[], 0.55);
        let shot = Shot { name: "x".into(), img: dusty.clone(), orientation: 1, fnumber: Some(n), taken: None };
        let spots = spots_for(&shot, specks);
        let mut fixed = dusty.clone();
        remove::apply(&mut fixed, &spots, 1);
        (t.iter().map(|s| (*s, residual(&clean, &dusty, s), residual(&clean, &fixed, s))).collect(), spots)
    }

    /// The whole path on a new photo of the day: specks found by the stack, measured again in this
    /// photo, divided out. No core, ring or halo left a viewer could see (≤ 0.6 of an 8-bit level
    /// on average in any ring; the sky's noise is ~1.3 levels).
    #[test]
    fn found_specks_come_out_of_a_new_photo_without_a_trace() {
        let specks = day(&[11.0; 12]);
        assert_eq!(specks.len(), SENSOR.len());
        let (res, spots) = removed(7, 11.0, &specks);
        assert_eq!(spots.len(), SENSOR.len());
        for (t, b, a) in res {
            eprintln!("f/11 r {:>5.1} depth {:.3}: before {b:.2?}\n                          after  {a:.2?}", t.r, t.depth);
            assert!(a.core_bias.abs() < 0.6 && a.ring_bias < 0.6 && a.core_rms < 2.0, "{t:?}: {a:?}");
        }
    }

    /// Specks mapped at f/8–f/11 predict the faint wide blobs of an f/2.8 photo of the same body
    /// (where they can't be measured well), and those too faint to matter are left alone.
    #[test]
    fn narrow_aperture_map_predicts_wide_aperture_blobs() {
        let specks = day(&[8.0, 11.0, 8.0, 16.0, 11.0, 8.0, 11.0, 8.0, 2.8, 2.8, 2.8, 2.8]);
        assert!(specks.iter().all(|s| s.aperture.is_some()));
        let (res, spots) = removed(9, 2.8, &specks);
        for (t, b, a) in &res {
            eprintln!("f/2.8 r {:>5.1} depth {:.3}: before {b:.2?}\n                           after  {a:.2?}", t.r, t.depth);
            if t.depth >= aperture::MIN_DEPTH {
                assert!(a.core_bias.abs() < 0.6 && a.ring_bias < 0.6, "{t:?}: {a:?}");
            }
        }
        // f/1.4: the widest blob is spread too thin to see: not placed.
        let wide = Shot { name: "w".into(), img: scene(W, H, 11, &truth(1.4), 0.55), orientation: 1, fnumber: Some(1.4), taken: None };
        let s = spots_for(&wide, &specks);
        assert!(s.len() < spots.len(), "{} vs {}", s.len(), spots.len());
    }

    /// The day path on files: JPEGs with EXIF in a library day folder → "Remove dust" for the day
    /// → every photo's edit holds the specks; running it again replaces, never duplicates.
    #[test]
    fn day_removal_saves_spots_in_each_photos_edit() {
        let lib = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(lib.path().join(crate::library::STATE_DIR)).unwrap();
        let day = lib.path().join("2026").join("2026-11-27 Sky");
        std::fs::create_dir_all(&day).unwrap();
        // Five photos: above the three a speck needs to be confirmed (every speck is found with as
        // few as three, across seeds), and more than `remove_day` works on at once (4), so
        // it goes through its batches.
        const N: usize = 5;
        for i in 0..N as u64 {
            let p = day.join(format!("DSC{:05}.JPG", 100 + i));
            // A W×H photo stored at twice its size (each pixel 2×2): the decode halves the file
            // (DCT scaling) back to the W×H photo the analysis works on, as for a camera's JPEG.
            let small = scene(W, H, i + 40, &truth(11.0), 0.55);
            let big = image::imageops::resize(&small, W * 2, H * 2, image::imageops::FilterType::Nearest);
            std::fs::write(&p, crate::preview::encode_jpeg(&big, 95).unwrap()).unwrap();
            use little_exif::exif_tag::ExifTag;
            let mut md = little_exif::metadata::Metadata::new();
            md.set_tag(ExifTag::Make("Synthetic".into()));
            md.set_tag(ExifTag::Model("Body".into()));
            md.set_tag(ExifTag::FNumber(vec![little_exif::rational::uR64 { nominator: 11, denominator: 1 }]));
            md.set_tag(ExifTag::DateTimeOriginal(format!("2026:11:27 10:{:02}:00", i)));
            md.write_to_file(&p).unwrap();
        }
        let done = remove_day(&day, None, &|_, _| {}).unwrap();
        assert_eq!(done.len(), N);
        let edits = crate::develop::load_edits(lib.path());
        let counts: Vec<usize> = edits.values().map(|e| e.spots.len()).collect();
        assert!(counts.len() == N && counts.iter().all(|&n| n == SENSOR.len()), "{counts:?}");
        let again = remove_day(&day, None, &|_, _| {}).unwrap();
        assert_eq!(again.iter().map(|r| r.spots).sum::<usize>(), N * SENSOR.len());
        assert!(crate::develop::load_edits(lib.path()).values().all(|e| e.spots.len() == SENSOR.len()));
    }

    /// A "speck" that isn't there (a false positive from texture, EVAL day A clean) must never be
    /// divided out: on a clean textured photo nothing is placed, and nothing gets brighter.
    #[test]
    fn a_speck_that_isnt_there_is_never_divided_out() {
        let fake = Speck {
            x: 450.0 / W as f32,
            y: 450.0 / H as f32,
            r: 7.0 / W as f32,
            depth: 0.07,
            seen: 4,
            measurable: 4,
            confidence: 1.0,
            aperture: None,
            seeded: false,
            line: vec![],
            hits: vec![],
        };
        for seed in 0..6 {
            let clean = scene(W, H, seed + 60, &[], 0.55);
            let shot = Shot { name: "c".into(), img: clean.clone(), orientation: 1, fnumber: Some(8.0), taken: None };
            let spots = spots_for(&shot, std::slice::from_ref(&fake));
            assert!(spots.is_empty(), "seed {seed}: {spots:?}");
        }
    }

    /// Predicting beyond the narrowest aperture the map has seen is a guess (the dust's own size
    /// decides it): an f/32 photo gets only what it measures itself, never an extrapolation.
    #[test]
    fn no_extrapolation_past_the_narrowest_aperture_seen() {
        let specks = day(&[5.6, 8.0, 5.6, 8.0, 5.6, 8.0, 5.6, 8.0, 5.6]);
        assert!(!specks.is_empty());
        // A textured f/32 photo with no dust: the extrapolated specks would be deep and small
        // there; nothing measured, nothing placed.
        let img = scene(W, H, 77, &[], 0.0);
        let shot = Shot { name: "n".into(), img, orientation: 1, fnumber: Some(32.0), taken: None };
        let spots = spots_for(&shot, &specks);
        assert!(spots.is_empty(), "{spots:?}");
        let m = specks[0].aperture.unwrap();
        assert!(m.sure_at(2.0) && m.sure_at(8.0) && !m.sure_at(32.0));
    }

    #[test]
    fn merging_keeps_hand_placed_spots() {
        let hand = Spot { auto: false, ..Default::default() };
        let old = crate::develop::Edit { spots: vec![hand, Spot { auto: true, x: 0.1, ..Default::default() }], ..Default::default() };
        let new = Spot { auto: true, x: 0.9, ..Default::default() };
        let e = merge_into(&old, &[new]);
        assert_eq!(e.spots, vec![hand, new]);
    }
}
