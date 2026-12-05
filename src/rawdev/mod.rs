//! Raw develop (ADR 0023): exports, `shotseer render`, Publish's rendered JPEGs, Copy picture and
//! the Edit preview start from the **sensor data** instead of the JPEG the camera embedded in the
//! raw, which carries the camera's sharpening, noise reduction and JPEG compression that brightening
//! a dark frame turns into crunch. The grid, culling and thumbnails keep the embedded previews.
//!
//! 1. **Scene-linear RGB** (sRGB primaries, white balanced as shot, the camera's default crop, as
//!    stored): the sensor data read by `craft-raw` ([`sensor`]: Sony, Nikon, Canon, Fujifilm Bayer,
//!    Panasonic, Olympus, Pentax, Samsung) and demosaiced in-house ([`demosaic`]), else Core Image's
//!    RAW engine on a Mac ([`crate::apple::rawfilter`]). Clean: no sharpening, gentle noise reduction.
//! 2. **The camera match** ([`fit`]): a matrix and a tone curve fitted per photo against the
//!    camera's own JPEG of the same frame, so tone and colour, skin above all, are as shot and the
//!    edits tuned on that JPEG keep their look.
//! 3. 8-bit sRGB, the size asked for, oriented later like every other picture, and beside it the
//!    **HDR gain plane** (ADR 0029): per pixel, how much brighter the HDR rendition is than the SDR
//!    one ([`fit::Model::hdr_gain`]: 1 below the camera's knee, the highlights the shoulder squeezed
//!    under white given back above it), log-coded in 8 bits ([`gain_code`], [`gain_of`]).
//!
//! Whenever the output fits it (the Edit view, shares, web and sharing exports, `look`, `render
//! --size` up to half the sensor, after the crop: [`half_serves`]), the in-house route develops at
//! **half size**, one pixel per 2×2 quad with every channel moved to the quad's centre
//! ([`demosaic::Mode::Half`]); only a larger output demosaics every pixel. Half-size develops are
//! kept on disk (`half_cache`), so a photo developed before comes back without reading its sensor
//! data.
//!
//! Anything that can't be developed (a layout craft-raw doesn't read off the Mac, a damaged file, a fit that doesn't
//! match the camera's picture) falls back to the camera's picture, and the decision is remembered
//! for the file in this process, so the lens correction (`lens`) follows what was actually used.
//! Settings `develop_from_raw` (on by default) switches it; `SHOTSEER_RAW_DEVELOP=0|1` overrides
//! the setting (tests, comparisons).

pub mod demosaic;
pub mod fit;
pub mod merge;
pub mod sensor;

use image::{GrayImage, RgbImage};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Bumped when what a raw develop looks like changes (caches of developed pictures key on it).
pub const VERSION: u32 = 5;

/// The long edge of the copies the camera match is fitted on.
const FIT_LONG: u32 = 1024;

/// A fit worse than this (mean CIE 1976 ΔE against the camera's picture) means the raw base
/// doesn't match what the edits were made on: the camera's picture is used instead.
const MAX_FIT_DE: f32 = 8.0;

/// Files that failed to develop in this process (their camera picture is used).
static FAILED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Is raw develop switched on? `SHOTSEER_RAW_DEVELOP` wins over Settings `develop_from_raw`.
pub fn enabled() -> bool {
    match std::env::var("SHOTSEER_RAW_DEVELOP").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => crate::config::Settings::load().develop_from_raw,
    }
}

/// Will renders of `path` start from its sensor data? Switched on, a camera raw (not a DNG: `dng.rs`
/// has its own rule) that craft-raw or Core Image reads, and not failed before.
pub fn develops(path: &Path) -> bool {
    enabled() && can_develop(path) && !FAILED.lock().unwrap_or_else(|p| p.into_inner()).iter().any(|p| p == path)
}

/// Can this file be developed from raw here, whatever the setting? (Reads the header only.)
pub fn can_develop(path: &Path) -> bool {
    if crate::media::confirmed(path) != Some(crate::media::Format::CameraRaw) {
        return false;
    }
    if sensor::readable(path) {
        return true;
    }
    #[cfg(target_os = "macos")]
    if crate::apple::rawfilter::supports(path) {
        return true;
    }
    false
}

/// Which decoder made the scene-linear pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    /// Core Image's RAW engine (macOS).
    CoreImage,
    /// The sensor data read by craft-raw ([`sensor`]), demosaiced and matched by shotseer.
    CraftRaw,
}

/// The decoders to try, in order: craft-raw's sensor data first wherever it reads the file (on the
/// owner's frames it matched the camera closer than Core Image, ran faster, and it renders the
/// same on every OS; X-Trans through craft-develop's demosaic), then Core Image on a Mac for what it
/// doesn't read (compressed ORF, SRF). `SHOTSEER_RAW_ROUTE=coreimage` or `craftraw` forces one (to compare).
fn routes() -> Vec<Route> {
    match std::env::var("SHOTSEER_RAW_ROUTE").as_deref() {
        Ok("craftraw") => vec![Route::CraftRaw],
        Ok("coreimage") => vec![Route::CoreImage],
        _ if cfg!(target_os = "macos") => vec![Route::CraftRaw, Route::CoreImage],
        _ => vec![Route::CraftRaw],
    }
}

/// What [`develop_with`] reports besides the pixels.
#[derive(Debug, Clone)]
pub struct Developed {
    pub image: RgbImage,
    /// The HDR gain plane, the image's size ([`gain_of`] each code).
    pub gain: GrayImage,
    pub route: Route,
    pub model: fit::Model,
}

/// The stops the gain plane's 8-bit codes span: code 255 = 2^GAIN_STOPS.
pub const GAIN_STOPS: f32 = 4.0;

/// A gain (≥ 1) as the plane's code: log2, [`GAIN_STOPS`] over 0…255.
#[inline]
pub fn gain_code(g: f32) -> u8 {
    (g.max(1.0).log2() / GAIN_STOPS * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// The gain a plane's code stands for.
#[inline]
pub fn gain_of(code: u8) -> f32 {
    (code as f32 / 255.0 * GAIN_STOPS).exp2()
}

/// The photo developed from its sensor data, at most `max` px on its long edge, as stored (its
/// EXIF orientation not applied). None (and remembered: see [`develops`]) when it can't be.
pub fn develop(path: &Path, max: u32) -> Option<RgbImage> {
    develop_planes(path, max).map(|d| d.0)
}

/// [`develop`] with its HDR gain plane (ADR 0029).
pub fn develop_planes(path: &Path, max: u32) -> Option<(RgbImage, GrayImage)> {
    if !develops(path) {
        return None;
    }
    match develop_with(path, max, None) {
        Some(d) => Some((d.image, d.gain)),
        None => {
            tracing::warn!("{}: raw develop failed, using the camera's picture", path.display());
            FAILED.lock().unwrap_or_else(|p| p.into_inner()).push(path.to_path_buf());
            None
        }
    }
}

/// A set the camera shot to be merged, developed as one photo (`merge`): its frames merged on their
/// sensor data, developed with the reference frame's camera match (fitted on the reference alone, so
/// the merge's roll-off isn't taken for the camera's). None (the caller develops the frame itself)
/// when the merge or the reference's fit can't be made.
pub fn develop_merged(set: &merge::Set, p: merge::Params, max: u32) -> Option<(RgbImage, GrayImage)> {
    let reference = &set.frames[set.reference];
    if !develops(reference) {
        return None;
    }
    let iso = crate::media::read_meta(reference).and_then(|m| m.iso).unwrap_or(100);
    let chroma = p.chroma(nr_for(iso).2);
    let model = match cached_model(reference, Route::CraftRaw) {
        Some(m) => m,
        None => {
            from_sensor(reference, FIT_LONG, chroma)?;
            cached_model(reference, Route::CraftRaw)?
        }
    };
    // The camera match's curve read backwards: the merge's level the picture shows at a display value
    // (the HDR tone map aims there, so what it brings down isn't washed back to white).
    let level_for = |d: f32| {
        let (mut lo, mut hi) = (0f32, model.xmax.max(1.0));
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            if model.curve(mid) < d { lo = mid } else { hi = mid }
        }
        lo
    };
    let t = timed("the merge", || merge::mosaic(set, p, &level_for))?;
    let (image, mut plane) = develop_mosaic(reference, &t.mosaic, &model, max, chroma, false);
    // What the tone map brought down comes back on an HDR screen or export: the merge's restore map
    // (per quad) laid into the gain plane, where it asks for more than the camera's shoulder did.
    let restore = GrayImage::from_fn(t.qw as u32, t.qh as u32, |x, y| image::Luma([gain_code(t.restore[y as usize * t.qw + x as usize])]));
    let restore = image::imageops::resize(&restore, plane.width(), plane.height(), image::imageops::FilterType::Triangle);
    for (p, r) in plane.pixels_mut().zip(restore.pixels()) {
        p.0[0] = p.0[0].max(r.0[0]);
    }
    Some((image, plane))
}

/// Noise reduction for a photo's ISO: gentle (chroma first), a little more as ISO rises.
fn nr_for(iso: u32) -> (f32, f32, usize) {
    // (Core Image luminance, Core Image colour, in-house chroma radius)
    match iso {
        0..=400 => (0.10, 0.45, 1),
        401..=1600 => (0.20, 0.55, 2),
        1601..=6400 => (0.30, 0.65, 3),
        _ => (0.40, 0.75, 4),
    }
}

/// [`develop`] without the switch or the memory, on a chosen route (None: the first that works).
pub fn develop_with(path: &Path, max: u32, route: Option<Route>) -> Option<Developed> {
    let iso = crate::media::read_meta(path).and_then(|m| m.iso).unwrap_or(100);
    let (lnr, cnr, chroma) = nr_for(iso);
    let routes = match route {
        Some(r) => vec![r],
        None => routes(),
    };
    for r in routes {
        let out = match r {
            Route::CoreImage => core_image(path, max, lnr, cnr),
            Route::CraftRaw => from_sensor(path, max, chroma),
        };
        if let Some((image, gain, model)) = out {
            return Some(Developed { image, gain, route: r, model });
        }
    }
    None
}

/// The camera's own picture of the frame (its embedded JPEG), at least [`FIT_LONG`] px, as stored,
/// and the size that JPEG has in the file: the TIFF previews Shotseer reads, else craft-raw's (CR2's
/// strip, CR3, RAF, RW2, ORF).
fn camera_picture(path: &Path) -> Option<(RgbImage, (u32, u32))> {
    let decode = |b: Vec<u8>| Some((crate::preview::decode_jpeg(&b, FIT_LONG * 2)?, crate::preview::jpeg_size(&b)?));
    // `preview::embedded` asks craft-raw where Shotseer's TIFF walk finds nothing large enough.
    match crate::preview::embedded(path, FIT_LONG * 2) {
        Some(crate::preview::Preview::Jpeg(b)) => decode(b),
        _ => None,
    }
}

/// Is the mosaic's default crop the camera picture's frame? A full-size picture (90% of the crop's
/// long edge or more) must be exactly the crop's size: crops, subjects, keep-outs and spots are
/// fractions of that frame, and a decoder's crop a few pixels off (craft-raw's PEF frame is the
/// active area, 20 px wider than the camera's) would move them. A reduced preview only shows the
/// aspect ([`match_camera`] holds it to 0.5%).
fn same_frame(m: &sensor::Mosaic, (jw, jh): (u32, u32)) -> bool {
    let (jw, jh) = (jw as usize, jh as usize);
    jw.max(jh) * 10 < m.w.max(m.h) * 9 || (jw, jh) == (m.w, m.h)
}

/// Where a photo's fitted camera match is kept: by content (size and its first and last 64 KB, as
/// thumbnails are), route and [`VERSION`], so the Edit preview and every export use the same fit
/// and a renamed or moved photo keeps it.
fn cache_file(path: &Path, route: Route) -> Option<PathBuf> {
    let len = std::fs::metadata(path).ok()?.len();
    let key = crate::thumbs::content_key(path, len)?;
    Some(cache_root().join(format!("v{VERSION}")).join(format!("{key}-{route:?}.bin").to_lowercase()))
}

/// A temporary name beside `f` no other writer (process or thread) uses.
fn tmp_name(f: &Path) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    f.with_extension(format!("tmp{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
}

/// `<cache>/shotseer/rawdev`, or `SHOTSEER_RAWDEV_CACHE`.
fn cache_root() -> PathBuf {
    if cfg!(test) {
        // Tests never touch the user's cache.
        return std::env::temp_dir().join(format!("shotseer-test-rawdev-{}", std::process::id()));
    }
    std::env::var_os("SHOTSEER_RAWDEV_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("rawdev"))
}

/// The photo's camera match: from the cache, else fitted (`small` makes the scene-linear copy to fit
/// on: pixels, width, height) and kept. Only the Core Image route (a Mac) asks.
#[cfg(target_os = "macos")]
fn camera_match(path: &Path, route: Route, small: impl FnOnce() -> Option<(Vec<f32>, usize, usize)>) -> Option<fit::Model> {
    if let Some(m) = cached_model(path, route) {
        return Some(m);
    }
    let (camera, _) = timed("the camera's picture", || camera_picture(path))?;
    fit_and_keep(path, route, &camera, small)
}

/// The photo's fitted camera match from the cache.
fn cached_model(path: &Path, route: Route) -> Option<fit::Model> {
    std::fs::read(cache_file(path, route)?).ok().and_then(|b| fit::Model::from_bytes(&b))
}

/// Fit the camera match against `camera` (the camera's picture) and keep it in the cache.
fn fit_and_keep(
    path: &Path,
    route: Route,
    camera: &RgbImage,
    small: impl FnOnce() -> Option<(Vec<f32>, usize, usize)>,
) -> Option<fit::Model> {
    let (lin, w, h) = timed("the fit's copy", small)?;
    let model = timed("the camera match", || match_camera(path, &lin, w, h, camera, route == Route::CraftRaw))?;
    if let Some(f) = cache_file(path, route) {
        let tmp = tmp_name(&f);
        let saved = f.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::write(&tmp, model.to_bytes()).is_ok()
            && std::fs::rename(&tmp, &f).is_ok();
        if !saved {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Some(model)
}

/// The fit's size for a frame of `w`×`h`.
fn fit_size(w: u32, h: u32) -> (usize, usize) {
    let s = (FIT_LONG as f32 / w.max(h) as f32).min(1.0);
    (((w as f32 * s).round() as usize).max(16), ((h as f32 * s).round() as usize).max(16))
}

/// Fit the camera match: `small` scene-linear (`sw`×`sh`) against the camera's picture. The two
/// must be the same frame: an aspect more than 0.5% apart is refused, and with `placed` so is a raw
/// whose picture lands more than [`MAX_SHIFT`] off the camera's (a decoder's crop that isn't the
/// camera's frame: craft-raw places some older bodies' crops from the image size alone).
fn match_camera(path: &Path, small: &[f32], sw: usize, sh: usize, camera: &RgbImage, placed: bool) -> Option<fit::Model> {
    let (cw, ch) = camera.dimensions();
    if ((sw as f32 / sh as f32) / (cw as f32 / ch as f32) - 1.0).abs() > 0.005 {
        tracing::debug!("raw frame {sw}x{sh} isn't the camera's {cw}x{ch}");
        return None;
    }
    let (fw, fh) = fit_size(sw as u32, sh as u32);
    let base = area_resize(small, sw, sh, fw, fh);
    let cam: Vec<f32> = camera.as_raw().iter().map(|&v| v as f32 / 255.0).collect();
    let mut jpg = area_resize(&cam, cw as usize, ch as usize, fw, fh);
    // A little blur on both: what's left of detail, sharpening and JPEG blocks drops out, colour and
    // tone stay.
    soften(&mut jpg, fw, fh);
    // The camera corrected the lens's distortion in its picture (Nikon's Z lenses always; Sony's with
    // Lens Comp. on): the fit sees the raw in the same geometry. Where the file doesn't say (Canon's and
    // Fujifilm's settings aren't read), the frame decides: with the correction, else without it.
    let distortion = camera_distortion(path, fw as f32 / fh as f32);
    let tries: Vec<Option<&crate::lens::model::Correction>> = match &distortion {
        Some((c, true)) => vec![Some(c)],
        Some((c, false)) if placed => vec![Some(c), None],
        Some((c, false)) => vec![Some(c)],
        None => vec![None],
    };
    let vignette = Vignette::of(path, fw as f32 / fh as f32);
    for (i, warped) in tries.iter().enumerate() {
        let last = i + 1 == tries.len();
        let mut lin = match warped {
            Some(c) => warp(&base, fw, fh, c),
            None => base.clone(),
        };
        // The camera corrected vignetting in its picture (on its sensor data): the fit sees the raw
        // corrected the same way.
        if let Some(v) = &vignette {
            for (i, p) in lin.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let g = v.gain(((i % fw) as f32 + 0.5) / fw as f32, ((i / fw) as f32 + 0.5) / fh as f32);
                *p = p.map(|v| v * g);
            }
        }
        soften(&mut lin, fw, fh);
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let model = fit::fit(&lin, &jpg, fw, fh, identity)?;
        if model.fit_de > MAX_FIT_DE {
            tracing::warn!("raw develop: the camera match is off by ΔE {:.1}, using the camera's picture", model.fit_de);
            return None;
        }
        if placed {
            let (dx, dy) = frame_shift(&lin, &jpg, fw, fh, &model);
            tracing::debug!("raw develop: the raw's picture lands ({dx:+.2}, {dy:+.2}) px of {fw}x{fh} off the camera's");
            if dx.hypot(dy) > MAX_SHIFT {
                if !last {
                    tracing::debug!("raw develop: the camera's picture isn't corrected for distortion, it seems: fitting without");
                    continue;
                }
                tracing::warn!(
                    "raw develop: the sensor data's frame is ({dx:+.2}, {dy:+.2}) px of {fw}x{fh} off the camera's, using the camera's picture"
                );
                return None;
            }
        }
        return Some(model);
    }
    None
}

/// How far (px at the fit's size) a raw's picture may land from the camera's: 0.2 px of 1024 is
/// 1.4 px on a 7008 px frame. The owner's A7 V frames measure 0.00 to 0.08.
const MAX_SHIFT: f32 = 0.2;

/// Where the raw's picture (`lin`, through the fitted `model`) lands on the camera's (`jpg`), in px
/// at their size `w`×`h`: block matching on luminance gradients over the middle 60% (where the lens
/// moves little), ±3 px, sub-pixel by a parabola through the best cost and its neighbours.
fn frame_shift(lin: &[f32], jpg: &[f32], w: usize, h: usize, model: &fit::Model) -> (f32, f32) {
    const R: isize = 3;
    if w < 64 || h < 64 {
        return (0.0, 0.0);
    }
    let mut px: Vec<[f32; 3]> = lin.as_chunks::<3>().0.to_vec();
    let raw: Vec<[f32; 2]> = px.iter().map(|p| fit::raw_range(*p)).collect();
    model.apply_many(&mut px, &raw);
    let luma = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let a: Vec<f32> = px.iter().map(luma).collect();
    let b: Vec<f32> = jpg.as_chunks::<3>().0.iter().map(luma).collect();
    let grad = |img: &[f32], x: usize, y: usize| (img[y * w + x + 1] - img[y * w + x - 1], img[(y + 1) * w + x] - img[(y - 1) * w + x]);
    let n = (2 * R + 1) as usize;
    let cost: Vec<f32> = (0..n * n)
        .into_par_iter()
        .map(|k| {
            let (dx, dy) = ((k % n) as isize - R, (k / n) as isize - R);
            let mut s = 0f32;
            for y in h / 5..h * 4 / 5 {
                for x in w / 5..w * 4 / 5 {
                    let (ga, gb) = (grad(&a, x, y), grad(&b, (x as isize - dx) as usize, (y as isize - dy) as usize));
                    s += (ga.0 - gb.0).abs() + (ga.1 - gb.1).abs();
                }
            }
            s
        })
        .collect();
    let best = (0..n * n).min_by(|&i, &j| cost[i].total_cmp(&cost[j])).unwrap_or(n * n / 2);
    let (bx, by) = (best % n, best / n);
    let sub = |m: f32, c: f32, p: f32| if m + p - 2.0 * c > 0.0 { 0.5 * (m - p) / (m + p - 2.0 * c) } else { 0.0 };
    let fx = if bx > 0 && bx < n - 1 { sub(cost[by * n + bx - 1], cost[best], cost[by * n + bx + 1]) } else { 0.0 };
    let fy = if by > 0 && by < n - 1 { sub(cost[(by - 1) * n + bx], cost[best], cost[(by + 1) * n + bx]) } else { 0.0 };
    (bx as f32 - R as f32 + fx, by as f32 - R as f32 + fy)
}

/// A 3×3 binomial blur of an RGB float picture (edges clamped).
fn soften(img: &mut [f32], w: usize, h: usize) {
    let src = img.to_vec();
    let at = |x: isize, y: isize, c: usize| src[((y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize) * 3 + c];
    img.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let y = y as isize;
        for x in 0..w as isize {
            for c in 0..3 {
                let mut v = 0.0;
                for (dy, ky) in [(-1, 1.0), (0, 2.0), (1, 1.0)] {
                    for (dx, kx) in [(-1, 1.0), (0, 2.0), (1, 1.0)] {
                        v += ky * kx * at(x + dx, y + dy, c);
                    }
                }
                row[x as usize * 3 + c] = v / 16.0;
            }
        }
    });
}

/// Area-average an RGB float picture to exactly `nw`×`nh` (fractional pixel footprints, so both
/// pictures of a fit cover the same area whatever their sizes).
pub fn area_resize(src: &[f32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<f32> {
    let weights = |n: usize, nn: usize| -> Vec<Vec<(usize, f32)>> {
        let s = n as f64 / nn as f64;
        (0..nn)
            .map(|i| {
                let (a, b) = (i as f64 * s, (i + 1) as f64 * s);
                let mut v = vec![];
                let mut j = a.floor() as usize;
                while (j as f64) < b && j < n {
                    let lo = a.max(j as f64);
                    let hi = b.min(j as f64 + 1.0);
                    if hi > lo {
                        v.push((j, ((hi - lo) / s) as f32));
                    }
                    j += 1;
                }
                v
            })
            .collect()
    };
    let (wx, wy) = (weights(w, nw), weights(h, nh));
    // Rows first, then columns.
    let mut tmp = vec![0f32; h * nw * 3];
    tmp.par_chunks_mut(nw * 3).enumerate().for_each(|(y, row)| {
        for (x, ws) in wx.iter().enumerate() {
            let mut acc = [0f32; 3];
            for &(j, k) in ws {
                let p = &src[(y * w + j) * 3..][..3];
                for c in 0..3 {
                    acc[c] += p[c] * k;
                }
            }
            row[x * 3..x * 3 + 3].copy_from_slice(&acc);
        }
    });
    let mut out = vec![0f32; nh * nw * 3];
    out.par_chunks_mut(nw * 3).enumerate().for_each(|(y, row)| {
        for &(j, k) in &wy[y] {
            let src = &tmp[j * nw * 3..][..nw * 3];
            for (o, s) in row.iter_mut().zip(src) {
                *o += s * k;
            }
        }
    });
    out
}

/// The distortion part of the lens correction a raw develop gets, laid on the stored frame of
/// `aspect`, when the camera's own picture had distortion corrected (`true`) or the file doesn't say
/// (`false`).
fn camera_distortion(path: &Path, aspect: f32) -> Option<(crate::lens::model::Correction, bool)> {
    let said = crate::lens::exif::read_with_corrections(path)?.in_camera.distortion;
    if said == Some(false) {
        return None;
    }
    let c = crate::lens::raw_correction(path, aspect as f64)?;
    c.lut.iter().any(|e| (0..3).any(|i| (e[i] - 1.0).abs() > 1e-5)).then_some((c, said.is_some()))
}

/// `src` (`w`×`h` RGB, linear) resampled through `c`'s geometry as `lens::correct` does (pixel
/// centres at +0.5, bilinear, edge-clamped), without its vignetting.
fn warp(src: &[f32], w: usize, h: usize, c: &crate::lens::model::Correction) -> Vec<f32> {
    let (wf, hf) = (w as f32, h as f32);
    let ctr = [c.center[0] * wf, c.center[1] * hf];
    let norm = ctr[0].max(wf - ctr[0]).hypot(ctr[1].max(hf - ctr[1]));
    let sample = |x: f32, y: f32, ch: usize| {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let cx = |v: f32| (v as isize).clamp(0, w as isize - 1) as usize;
        let cy = |v: f32| (v as isize).clamp(0, h as isize - 1) as usize;
        let at = |xx: usize, yy: usize| src[(yy * w + xx) * 3 + ch];
        let (xa, xb, ya, yb) = (cx(x0), cx(x0 + 1.0), cy(y0), cy(y0 + 1.0));
        at(xa, ya) * (1.0 - fx) * (1.0 - fy) + at(xb, ya) * fx * (1.0 - fy) + at(xa, yb) * (1.0 - fx) * fy + at(xb, yb) * fx * fy
    };
    let mut out = vec![0f32; src.len()];
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let oy = y as f32 + 0.5 - ctr[1];
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let ox = x as f32 + 0.5 - ctr[0];
            let m = c.at((ox * ox + oy * oy).sqrt() / norm);
            for (ch, v) in px.iter_mut().enumerate() {
                *v = sample(ctr[0] + ox * m[ch], ctr[1] + oy * m[ch], ch);
            }
        }
    });
    out
}

/// The vignetting shotseer's lens step corrects on a raw develop (`lens::raw_correction`, Sony's own
/// data), over the frame as stored. The camera corrects vignetting on its sensor data, before its tone
/// curve; the lens step multiplies the developed picture's linear light after the curve. So the base
/// is made as the camera would (the gain on the sensor data) and divided by the same gain after the
/// curve: the lens step then gives back exactly the camera's way, in shadows and highlights alike.
struct Vignette {
    c: crate::lens::model::Correction,
    norm: f32,
    aspect: f32,
    /// Display → linear and linear → display, fine tables.
    dec: Vec<f32>,
    enc: Vec<f32>,
}

const ENC: usize = 1 << 16;

impl Vignette {
    fn of(path: &Path, aspect: f32) -> Option<Vignette> {
        let c = crate::lens::raw_correction(path, aspect as f64)?;
        if c.lut.iter().all(|e| (e[3] - 1.0).abs() < 1e-4) {
            return None;
        }
        let norm = crate::lens::model::norm(aspect as f64, 1.0, [c.center[0] as f64, c.center[1] as f64]) as f32;
        let srgb_to_lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let lin_to_srgb = |v: f32| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        let dec = (0..4096).map(|i| srgb_to_lin(i as f32 / 4095.0)).collect();
        // Square-root spacing: shadows get most of the entries.
        let enc = (0..ENC).map(|i| lin_to_srgb((i as f32 / (ENC - 1) as f32).powi(2))).collect();
        Some(Vignette { c, norm, aspect, dec, enc })
    }

    /// The gain at (u, v), fractions of the stored frame.
    #[inline]
    fn gain(&self, u: f32, v: f32) -> f32 {
        let (x, y) = ((u - self.c.center[0]) * self.aspect, v - self.c.center[1]);
        self.c.at(x.hypot(y) / self.norm)[3].max(1e-3)
    }

    /// Display value `d` with `gain` taken out of its linear light.
    #[inline]
    fn divide(&self, d: f32, gain: f32) -> f32 {
        let f = d.clamp(0.0, 1.0) * 4095.0;
        let i = (f as usize).min(4094);
        let lin = (self.dec[i] + (self.dec[i + 1] - self.dec[i]) * (f - i as f32)) / gain;
        let t = lin.clamp(0.0, 1.0).sqrt() * (ENC - 1) as f32;
        let j = (t as usize).min(ENC - 2);
        self.enc[j] + (self.enc[j + 1] - self.enc[j]) * (t - j as f32)
    }
}

/// Render rows `y0…` of scene-linear RGB through the camera match into the 8-bit picture, and their
/// HDR gains (`hdr`: the model's table) into the gain plane.
fn write_rows(
    out: &mut RgbImage,
    plane: &mut GrayImage,
    y0: u32,
    rows: &[f32],
    model: &fit::Model,
    hdr: &fit::HdrTable,
    vig: Option<&Vignette>,
) {
    let (w, h) = (out.width() as usize, out.height() as f32);
    let dst = &mut out.as_mut()[y0 as usize * w * 3..][..rows.len()];
    let gdst = &mut plane.as_mut()[y0 as usize * w..][..rows.len() / 3];
    let byte = |v: f32| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    let m = &model.m;
    dst.par_chunks_mut(w * 3).zip(gdst.par_chunks_mut(w)).zip(rows.par_chunks(w * 3)).enumerate().for_each(|(j, ((d, gd), s))| {
        let v = (y0 as usize + j) as f32 + 0.5;
        let mut px: Vec<[f32; 3]> = s.as_chunks::<3>().0.to_vec();
        // The raw's smallest and largest channels, before the vignetting gain: where the sensor clipped.
        let raw: Vec<[f32; 2]> = px.iter().map(|p| fit::raw_range(*p)).collect();
        let gains: Option<Vec<f32>> = vig.map(|vg| (0..w).map(|x| vg.gain((x as f32 + 0.5) / w as f32, v / h)).collect());
        if let Some(g) = &gains {
            for (p, &g) in px.iter_mut().zip(g) {
                *p = p.map(|c| c * g);
            }
        }
        // The HDR gain from the brightest channel after the matrix, as the model's shoulder sees it.
        for (o, p) in gd.iter_mut().zip(&px) {
            let mx = (0..3).map(|c| m[c][0] * p[0] + m[c][1] * p[1] + m[c][2] * p[2]).fold(f32::MIN, f32::max);
            *o = gain_code(hdr.gain(mx));
        }
        model.apply_many(&mut px, &raw);
        let o = d.as_chunks_mut::<3>().0;
        match (vig, &gains) {
            (Some(vg), Some(g)) => {
                for ((o, p), &g) in o.iter_mut().zip(&px).zip(g) {
                    *o = p.map(|c| byte(vg.divide(c, g)));
                }
            }
            _ => {
                for (o, p) in o.iter_mut().zip(&px) {
                    *o = p.map(byte);
                }
            }
        }
    });
}

const BAND: u32 = 256;

#[cfg(target_os = "macos")]
fn core_image(path: &Path, max: u32, lnr: f32, cnr: f32) -> Option<(RgbImage, GrayImage, fit::Model)> {
    use crate::apple::rawfilter::{Decoder, Nr};
    let nr = Nr { luminance: lnr, colour: cnr };
    let probe = Decoder::open(path, 1.0, nr)?;
    let long = probe.width.max(probe.height);
    let model = camera_match(path, Route::CoreImage, || {
        let small = Decoder::open(path, ((FIT_LONG * 2) as f32 / long as f32).min(1.0), nr)?;
        Some((small.rows(0, small.height), small.width as usize, small.height as usize))
    })?;
    let full = if max >= long { probe } else { Decoder::open(path, max as f32 / long as f32, nr)? };
    let vig = Vignette::of(path, full.width as f32 / full.height as f32);
    let mut out = RgbImage::new(full.width, full.height);
    let mut plane = GrayImage::new(full.width, full.height);
    let hdr = model.hdr_table();
    let mut y = 0;
    while y < full.height {
        let y1 = (y + BAND).min(full.height);
        let rows = full.rows(y, y1);
        if rows.len() != (y1 - y) as usize * full.width as usize * 3 {
            return None;
        }
        write_rows(&mut out, &mut plane, y, &rows, &model, &hdr, vig.as_ref());
        y = y1;
    }
    Some((crate::preview::fit(out, max), crate::preview::fit(plane, max), model))
}

#[cfg(not(target_os = "macos"))]
fn core_image(_: &Path, _: u32, _: f32, _: f32) -> Option<(RgbImage, GrayImage, fit::Model)> {
    None
}

/// Does a half-size develop (one pixel per 2×2 quad, `long` / 2 on the long edge) serve a request
/// of `max` px? Up to its own size, plus the margin `develop::render_sized` asks over what the output
/// needs (2% + 4 px), so a render whose output fits half size takes it. A crop raises what
/// `render_sized` asks for (it decodes so the cropped frame has the output's pixels), so it only
/// lands here when the cropped frame still fits.
pub fn half_serves(max: u32, long: usize) -> bool {
    max as f32 <= ((long / 2) as f32 * 1.02).ceil() + 4.0
}

/// Log how long a step of a develop took (`SHOTSEER_LOG=debug`).
fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let t = std::time::Instant::now();
    let v = f();
    tracing::debug!("rawdev: {what} {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    v
}

fn from_sensor(path: &Path, max: u32, chroma: usize) -> Option<(RgbImage, GrayImage, fit::Model)> {
    // A half-size develop made before (the disk cache) serves without reading the sensor data.
    if let Some(hit) = half_cache::get(path, max, chroma) {
        return Some(hit);
    }
    // Without a fit yet, the camera's picture (a JPEG decode, mostly on one core) is read while
    // the sensor data is.
    let cached = cached_model(path, Route::CraftRaw);
    let (m, camera) = match cached {
        Some(_) => (timed("read the mosaic", || sensor::read(path)), None),
        None => rayon::join(|| timed("read the mosaic", || sensor::read(path)), || timed("the camera's picture", || camera_picture(path))),
    };
    let m = m?;
    // The fit's copy from whole quads (half size), then area-averaged.
    let model = match cached {
        Some(model) => model,
        None => {
            let (camera, frame) = camera?;
            if !same_frame(&m, frame) {
                tracing::warn!(
                    "raw develop: the sensor data's frame {}x{} isn't the camera's {}x{}, using the camera's picture",
                    m.w,
                    m.h,
                    frame.0,
                    frame.1
                );
                return None;
            }
            fit_and_keep(path, Route::CraftRaw, &camera, || {
                let q = demosaic::Developer::new(&m, demosaic::Mode::Quads, 0);
                Some((q.rows(0, q.height), q.width as usize, q.height as usize))
            })?
        }
    };
    let (image, plane) = develop_mosaic(path, &m, &model, max, chroma, true);
    Some((image, plane, model))
}

/// A mosaic developed through `model` (the camera match of `path`, whose vignetting is divided out),
/// at most `max` px; `keep`: a half-size develop goes to the disk cache under `path`.
fn develop_mosaic(path: &Path, m: &sensor::Mosaic, model: &fit::Model, max: u32, chroma: usize, keep: bool) -> (RgbImage, GrayImage) {
    let half = half_serves(max, m.w.max(m.h));
    let dev = demosaic::Developer::new(m, if half { demosaic::Mode::Half } else { demosaic::Mode::Full }, chroma);
    let vig = Vignette::of(path, dev.width as f32 / dev.height as f32);
    let mut out = RgbImage::new(dev.width, dev.height);
    let mut plane = GrayImage::new(dev.width, dev.height);
    let hdr = model.hdr_table();
    timed(if half { "develop at half size" } else { "develop at full size" }, || {
        let (mut t_rows, mut t_apply) = (0f64, 0f64);
        let mut y = 0;
        while y < dev.height {
            let y1 = (y + BAND).min(dev.height);
            let t = std::time::Instant::now();
            let rows = dev.rows(y, y1);
            let t2 = std::time::Instant::now();
            write_rows(&mut out, &mut plane, y, &rows, model, &hdr, vig.as_ref());
            t_rows += (t2 - t).as_secs_f64();
            t_apply += t2.elapsed().as_secs_f64();
            y = y1;
        }
        tracing::debug!("rawdev: demosaic and noise reduction {:.0} ms, camera match applied {:.0} ms", t_rows * 1e3, t_apply * 1e3);
    });
    if half && keep {
        half_cache::put(path, chroma, vig.as_ref(), &out, &plane);
    }
    (crate::preview::fit(out, max), crate::preview::fit(plane, max))
}

/// Half-size develops kept on disk (`<cache>/shotseer/rawdev/v<VERSION>/half`), so the Edit view's
/// source, previews, shares and web-sized exports of a photo developed before come back in
/// milliseconds instead of reading the sensor data again: 8-bit RGB as the camera match rendered it
/// (before any edit, orientation or lens step) followed by its HDR gain plane, keyed by the photo's content, the noise reduction
/// and the vignetting divided out (Sony's data, or a lens profile the owner added). The model comes
/// from its own cache (a hit needs both). Least recently used files go once the folder passes
/// [`half_cache::CAP_MB`] (`SHOTSEER_RAWDEV_HALF_MB` overrides; 0 switches it off).
mod half_cache {
    use super::*;

    /// About 60 photos of a 33 MP body (24.5 MB each, and 8.2 MB of gain plane).
    pub const CAP_MB: u64 = 2048;
    const TAG: &[u8] = b"SRDH2\0";

    fn cap() -> u64 {
        std::env::var("SHOTSEER_RAWDEV_HALF_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(CAP_MB) << 20
    }

    fn dir() -> PathBuf {
        cache_root().join(format!("v{VERSION}")).join("half")
    }

    fn file(path: &Path, chroma: usize) -> Option<PathBuf> {
        let len = std::fs::metadata(path).ok()?.len();
        let key = crate::thumbs::content_key(path, len)?;
        Some(dir().join(format!("{key}-r{chroma}.rgb")))
    }

    /// What the vignetting divided out was (a lens profile added later changes it).
    fn vig_key(vig: Option<&Vignette>) -> [u8; 16] {
        let mut h = blake3::Hasher::new();
        if let Some(v) = vig {
            for e in &v.c.lut {
                e.iter().for_each(|f| _ = h.update(&f.to_le_bytes()));
            }
            v.c.center.iter().for_each(|f| _ = h.update(&f.to_le_bytes()));
        }
        let mut k = [0u8; 16];
        k.copy_from_slice(&h.finalize().as_bytes()[..16]);
        k
    }

    const HEAD: usize = 6 + 8 + 16;

    /// The cached half-size develop of `path` (resized to `max`) and its model, when there is one and
    /// half size serves `max`.
    pub fn get(path: &Path, max: u32, chroma: usize) -> Option<(RgbImage, GrayImage, fit::Model)> {
        use std::io::Read;
        if cap() == 0 {
            return None;
        }
        let f = file(path, chroma)?;
        let mut fh = std::fs::File::open(&f).ok()?;
        let mut head = [0u8; HEAD];
        fh.read_exact(&mut head).ok()?;
        let (w, h) = (u32::from_le_bytes(head[6..10].try_into().ok()?), u32::from_le_bytes(head[10..14].try_into().ok()?));
        if !head.starts_with(TAG) || w == 0 || h == 0 || !half_serves(max, 2 * w.max(h) as usize) {
            return None;
        }
        let model = std::fs::read(cache_file(path, Route::CraftRaw)?).ok().and_then(|b| fit::Model::from_bytes(&b))?;
        if head[14..] != vig_key(Vignette::of(path, w as f32 / h as f32).as_ref()) {
            return None;
        }
        let mut px = vec![0u8; w as usize * h as usize * 3];
        fh.read_exact(&mut px).ok()?;
        let img = RgbImage::from_raw(w, h, px)?;
        let mut gp = vec![0u8; w as usize * h as usize];
        fh.read_exact(&mut gp).ok()?;
        let plane = GrayImage::from_raw(w, h, gp)?;
        // Recently used: kept longest.
        let _ = fh.set_modified(std::time::SystemTime::now());
        tracing::debug!("rawdev: half size from the disk cache");
        Some((crate::preview::fit(img, max), crate::preview::fit(plane, max), model))
    }

    pub fn put(path: &Path, chroma: usize, vig: Option<&Vignette>, img: &RgbImage, plane: &GrayImage) {
        let cap = cap();
        if cap == 0 {
            return;
        }
        let Some(f) = file(path, chroma) else { return };
        let tmp = tmp_name(&f);
        let mut b = Vec::with_capacity(HEAD + img.as_raw().len() + plane.as_raw().len());
        b.extend_from_slice(TAG);
        b.extend_from_slice(&img.width().to_le_bytes());
        b.extend_from_slice(&img.height().to_le_bytes());
        b.extend_from_slice(&vig_key(vig));
        b.extend_from_slice(img.as_raw());
        b.extend_from_slice(plane.as_raw());
        let saved = f.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::write(&tmp, &b).is_ok()
            && std::fs::rename(&tmp, &f).is_ok();
        if !saved {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        trim(&dir(), cap);
    }

    /// Delete the least recently used files until the folder holds at most `cap` bytes.
    fn trim(dir: &Path, cap: u64) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                (m.is_file() && e.path().extension().is_some_and(|x| x == "rgb"))
                    .then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        for (_, len, p) in files {
            if total <= cap {
                break;
            }
            if std::fs::remove_file(&p).is_ok() {
                total -= len;
            }
        }
    }
}

#[cfg(test)]
mod tests;
