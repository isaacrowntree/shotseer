//! Lens detection and correction (ADR 0016, research in `docs/research/lens.md`).
//!
//! * **Detection**: camera body, lens (EXIF LensModel / LensMake / LensSpecification), focal
//!   length, aperture and focus distance, from a few kilobytes of the file ([`exif`]). A lens the
//!   file doesn't name (manual, adapted without contacts: Sony writes "----") is unknown, and
//!   unknown means no correction, never a guess.
//! * **Correction**: distortion, vignetting and lateral CA, from (a) the file's own data (Sony's
//!   raw correction parameters, DNG WarpRectilinear / FixVignetteRadial opcodes), else (b) the
//!   lensfun database when its component is installed ([`lensfun`]), else (c) nothing, with the
//!   reason in [`Report::note`]. A lens profile the owner added (an Adobe `.lcp`, [`lcp`]) that
//!   matches the lens comes before all of them. Only what the picture still needs: a camera-rendered picture
//!   (JPEG, a raw's embedded preview) is corrected only where the camera says it had that
//!   correction off, so nothing is corrected twice.
//! * Applied first, in linear light, before straighten, crop and tone ([`apply`]); the WebGL
//!   preview applies the same [`model::Correction`] table (`src/develop/gpu/shaders/lens.wgsl`).

pub mod exif;
pub mod lcp;
pub mod lensfun;
pub mod model;
#[cfg(test)]
mod tests;

use crate::preview::{Buf, Layer, Px};
use model::{Correction, Parts, Radial};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Per photo: correct the lens automatically (the default) or not at all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum LensMode {
    #[default]
    Auto,
    Off,
}

/// Where the correction comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase", rename = "LensSource")]
pub enum Source {
    /// The file's own data (Sony's raw parameters, DNG opcodes).
    File,
    /// The lensfun database.
    Lensfun,
    /// A lens profile the owner added (`shotseer lens add-profile`).
    Profile,
    None,
}

/// What shotseer knows about a photo's lens and what it does about it: the info panel's lens line,
/// `shotseer info`.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename = "LensReport")]
pub struct Report {
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// "24–70 mm f/2.8" from LensSpecification.
    pub spec: Option<String>,
    pub focal: Option<f64>,
    pub focal_35: Option<f64>,
    pub aperture: Option<f64>,
    /// Metres.
    pub focus_distance: Option<f64>,
    /// The lens is named by the file (else nothing is corrected).
    pub identified: bool,
    pub source: Source,
    /// What is corrected: "distortion", "vignetting", "chromatic aberration".
    pub corrects: Vec<String>,
    /// The owner's lens profile used ("Viltrox 26mm F2.8 FE (JPEG profile)"), if one was.
    pub profile: Option<String>,
    /// For people: why this correction, or why none.
    pub note: String,
}

/// The picture shotseer edits for this file, and what was already done to it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Picture {
    /// Rendered by the camera (a JPEG/HEIF, or a raw's embedded preview).
    Camera,
    /// A DNG's preview rendered by its converter, which applies the DNG's opcodes.
    DngPreview,
    /// Raw data developed by shotseer (a DNG's by `dng.rs`, any other raw's by `rawdev`): nothing
    /// corrected yet.
    RawDevelop,
    /// An export or edited file: corrections belong to whoever made it.
    Edited,
}

/// `long`: the long edge of the picture shotseer decoded (what `preview::decode` chose between a
/// DNG's preview and its raw data depends on it).
fn picture(path: &Path, f: &exif::FileLens, long: u32) -> Picture {
    use crate::media::Kind;
    match crate::media::classify(path) {
        Some(Kind::Rendered) => Picture::Edited,
        _ if crate::media::read_meta(path).is_some_and(|m| m.is_export()) => Picture::Edited,
        Some(Kind::Raw) if f.developed && !f.is_dng => Picture::RawDevelop,
        Some(Kind::Raw) if f.is_dng => {
            // preview::decode develops the raw only when the largest preview is under 90 % of what
            // was asked for, capped at 2048 px (its rule); a picture decoded from the preview is
            // never larger than the preview, one developed from raw is at least that size.
            let preview_long = match crate::preview::embedded(path, 0) {
                Some(crate::preview::Preview::Jpeg(b)) => crate::preview::jpeg_size(&b).map(|(w, h)| w.max(h)),
                Some(crate::preview::Preview::Rgb { width, height, .. }) => Some(width.max(height)),
                Some(crate::preview::Preview::Jxl(_)) => Some(u32::MAX),
                None => None,
            };
            if preview_long.is_some_and(|p| p as f64 >= long.min(2048) as f64 * 0.9) { Picture::DngPreview } else { Picture::RawDevelop }
        }
        _ => Picture::Camera,
    }
}

fn fmt_num(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

fn spec_text(s: [f64; 4]) -> String {
    let focal = if (s[1] - s[0]).abs() < 0.05 || s[1] <= 0.0 {
        format!("{} mm", fmt_num(s[0]))
    } else {
        format!("{}–{} mm", fmt_num(s[0]), fmt_num(s[1]))
    };
    let ap = match (s[2] > 0.0, s[3] > 0.0 && (s[3] - s[2]).abs() > 0.05) {
        (true, true) => format!(" f/{}–{}", fmt_num(s[2]), fmt_num(s[3])),
        (true, false) => format!(" f/{}", fmt_num(s[2])),
        _ => String::new(),
    };
    focal + &ap
}

/// The decision for one file, with the owner's lens profiles and the lens database to fall back on
/// (`None`: not installed).
fn decide(path: &Path, f: &exif::FileLens, user: &[lcp::Profile], db: Option<&lensfun::Db>, long: u32) -> (Report, Option<Radial>) {
    let identified = f.lens_model.is_some() && f.focal.is_some();
    let mut rep = Report {
        camera: match (&f.make, &f.model) {
            (Some(mk), Some(md)) if md.to_lowercase().starts_with(&mk.to_lowercase()) => Some(md.clone()),
            (Some(mk), Some(md)) => Some(format!("{mk} {md}")),
            (None, Some(md)) => Some(md.clone()),
            _ => None,
        },
        lens: f.lens_model.clone(),
        spec: f.lens_spec.map(spec_text),
        focal: f.focal,
        focal_35: f.focal_35,
        aperture: f.aperture,
        focus_distance: f.focus_distance,
        identified,
        source: Source::None,
        corrects: vec![],
        profile: None,
        note: String::new(),
    };
    if !identified {
        rep.note = "Lens not identified (a manual or adapted lens): not corrected".into();
        return (rep, None);
    }
    // What the picture still needs.
    let pic = picture(path, f, long);
    let need = match pic {
        Picture::Edited => {
            rep.note = "An edited or exported file: lens corrections belong to the editor that made it".into();
            return (rep, None);
        }
        Picture::DngPreview => {
            rep.note = "Already corrected: the DNG's preview was rendered with its lens data".into();
            return (rep, None);
        }
        Picture::RawDevelop => Parts::ALL,
        Picture::Camera => {
            let c = f.in_camera;
            Parts { distortion: c.distortion == Some(false), vignetting: c.vignetting == Some(false), ca: c.ca == Some(false) }
        }
    };
    if !need.any() {
        let c = f.in_camera;
        rep.note = if [c.distortion, c.vignetting, c.ca].iter().all(Option::is_some) {
            "Already corrected in camera (Lens Comp. on)".into()
        } else {
            "Corrected in camera, or the file doesn't say: left as the camera rendered it".into()
        };
        return (rep, None);
    }
    let label = |d: bool, v: bool, c: bool| {
        let mut out = vec![];
        if d {
            out.push("distortion".to_string());
        }
        if v {
            out.push("vignetting".to_string());
        }
        if c {
            out.push("chromatic aberration".to_string());
        }
        out
    };
    // (0) The owner's own profile for this lens: raw profiles for a raw develop, the others for
    // what the camera rendered; only the parts the picture still needs.
    let mut prof: Option<Radial> = None;
    let mut prof_have = Parts::NONE;
    if let Some(p) = lcp::find(user, f, pic == Picture::RawDevelop)
        && let Some((r, covered)) = p.radial(f.focal.unwrap_or(0.0), f.aperture, f.focus_distance, lcp::photo_crop(f), need)
    {
        rep.profile = Some(format!("{} ({} profile)", p.name, if p.raw { "raw" } else { "JPEG" }));
        prof_have = covered;
        prof = Some(r);
    }
    // One distortion curve carries distortion and CA together: the profile's, when it has one,
    // takes both; vignetting is separate.
    let prof_dist = prof.as_ref().is_some_and(|r| r.dist.is_some());
    let prof_vig = prof.as_ref().is_some_and(|r| r.vig.is_some());
    let need = need.without(Parts { distortion: prof_dist, ca: prof_dist, vignetting: prof_vig });
    // (a) The file's own data.
    let mut have = Parts::NONE;
    let mut file: Option<Radial> = None;
    if matches!(pic, Picture::Camera | Picture::RawDevelop)
        && let Some(s) = &f.sony
    {
        // Sony's parameters describe the raw: all of them for shotseer's raw develop; the picture
        // the camera rendered has them applied where Lens Comp. was on, so only the parts it had off.
        have = Parts {
            distortion: need.distortion,
            vignetting: need.vignetting && !s.vignetting.is_empty(),
            ca: need.ca && !s.ca_r.is_empty(),
        };
        file = Some(s.radial(have));
    } else if pic == Picture::RawDevelop
        && let Some(d) = &f.opcodes
    {
        have = Parts {
            distortion: need.distortion && d.has_warp(),
            vignetting: need.vignetting && d.vignette.is_some(),
            ca: need.ca && d.warp.len() >= 3,
        };
        file = Some(d.radial(need));
    }
    let file = file.filter(|r| !r.is_identity());
    if file.is_none() {
        have = Parts::NONE;
    }
    // (b) lensfun for what the file doesn't cover.
    let rest = need.without(have);
    let mut lf: Option<Radial> = None;
    let mut lf_note = None;
    if rest.any() {
        match db {
            None => lf_note = Some("lens profiles not installed (Settings → Updates & components)".to_string()),
            Some(db) => {
                let crop = f
                    .make
                    .as_deref()
                    .zip(f.model.as_deref())
                    .and_then(|(mk, md)| db.camera_crop(mk, md))
                    .or_else(|| f.focal_35.zip(f.focal).map(|(f35, fl)| f35 / fl).filter(|c| c.is_finite() && *c > 0.3));
                let maker = f.lens_make.as_deref().or(f.make.as_deref());
                match db.find(maker, f.lens_model.as_deref().unwrap_or(""), crop.unwrap_or(1.0)) {
                    None => lf_note = Some("no profile for this lens in the lens database".to_string()),
                    Some(l) => {
                        lf = l.radial(f.focal.unwrap_or(0.0), f.aperture, crop.unwrap_or(l.crop), rest);
                        if lf.is_none() {
                            lf_note = Some("the lens database has no calibration for this focal length".to_string());
                        }
                    }
                }
            }
        }
    }
    // Combine: the owner's profile first, then file data, lensfun filling in what's left.
    let (fdist, fvig) = file.as_ref().map(|r| (r.dist.is_some(), r.vig.is_some())).unwrap_or_default();
    let (ldist, lvig) = lf.as_ref().map(|r| (r.dist.is_some(), r.vig.is_some())).unwrap_or_default();
    let d = (prof_dist && prof_have.distortion) || (fdist && have.distortion) || (!fdist && ldist && rest.distortion);
    let ca = (prof_dist && prof_have.ca) || (fdist && have.ca) || (!fdist && ldist && rest.ca);
    let v = prof_vig || fvig || lvig;
    let from_prof = prof_dist || prof_vig;
    let from_file = fdist || fvig;
    let from_lf = (!fdist && ldist) || (!fvig && lvig);
    rep.corrects = label(d, v, ca);
    rep.source = if from_prof {
        Source::Profile
    } else if from_file {
        Source::File
    } else if from_lf {
        Source::Lensfun
    } else {
        Source::None
    };
    if !from_prof {
        rep.profile = None;
    }
    let merge = |a: Option<Radial>, b: Option<Radial>| match (a, b) {
        (Some(a), Some(b)) => {
            let framed = if a.dist.is_some() { a.framed } else { b.framed };
            Some(Radial { center: a.center, dist: a.dist.or(b.dist), vig: a.vig.or(b.vig), framed })
        }
        (a, b) => a.or(b),
    };
    let radial = merge(prof, merge(file, lf));
    let what = rep.corrects.join(", ");
    let others = match (from_file, from_lf) {
        (true, true) => " and the file's own lens data and the lensfun profile",
        (true, false) => " and the file's own lens data",
        (false, true) => " and the lensfun profile",
        (false, false) => "",
    };
    rep.note = match (rep.source, &lf_note) {
        (Source::None, Some(n)) => format!("Not corrected: {n}"),
        (Source::None, None) => "Not corrected: no correction data for this lens".into(),
        (Source::Profile, _) => format!("Corrected with your profile {}{others}: {what}", rep.profile.as_deref().unwrap_or("")),
        (Source::File, _) if from_lf => format!("Corrected from the file's own lens data and the lensfun profile: {what}"),
        (Source::File, _) => format!("Corrected from the file's own lens data: {what}"),
        (Source::Lensfun, _) => format!("Corrected with the lensfun profile: {what}"),
    };
    (rep, radial)
}

/// What shotseer knows and does about this photo's lens.
pub fn report(path: &Path) -> Option<Report> {
    let mut f = exif::read_with_corrections(path)?;
    f.developed = crate::rawdev::develops(path);
    let db = lensfun::installed();
    // As an export would decode it (develop::render, up to the 2048 px rule of preview::decode).
    Some(decide(path, &f, &lcp::installed(), db.as_deref(), 2048).0)
}

/// The correction for this photo (in Auto), laid out on its upright frame of `aspect` (w / h),
/// decoded at `long` px on its long edge; `developed`: the picture is shotseer's raw develop
/// (`rawdev`), not the camera's.
pub fn correction(path: &Path, aspect: f64, long: u32, developed: bool) -> Option<Correction> {
    let mut f = exif::read_with_corrections(path)?;
    f.developed = developed;
    let db = lensfun::installed();
    let (_, radial) = decide(path, &f, &lcp::installed(), db.as_deref(), long);
    Some(Correction::new(&radial?, aspect, f.orientation))
}

/// The correction shotseer's raw develop of `path` gets (as [`correction`] with `developed`), laid
/// out on the frame as stored (`aspect` = its width / height): `rawdev` fits its camera match on the
/// raw with this vignetting taken out, as the camera's picture had it.
pub fn raw_correction(path: &Path, aspect: f64) -> Option<Correction> {
    let mut f = exif::read_with_corrections(path)?;
    f.developed = true;
    let db = lensfun::installed();
    let (_, radial) = decide(path, &f, &lcp::installed(), db.as_deref(), 0);
    Some(Correction::new(&radial?, aspect, 1))
}

/// The develop step: `img` (the upright picture shotseer edits) with the lens corrected, unless
/// the edit turns it off or there is nothing to correct (`developed`: as [`correction`]). Called
/// before straighten and crop.
pub fn apply<P: Px>(path: &Path, lens: LensMode, img: Buf<P>, developed: bool, layer: Layer) -> Buf<P> {
    if lens == LensMode::Off || img.width() < 2 || img.height() < 2 {
        return img;
    }
    match correction(path, img.width() as f64 / img.height() as f64, img.width().max(img.height()), developed) {
        Some(c) => correct(&img, &c, layer),
        None => img,
    }
}

/// Resample `src` through `c`: per output pixel, the table at its radius gives where each colour
/// is read from and, for [`Layer::Light`], the vignetting gain, applied in linear light. One
/// implementation for every layout ([`Px`]): a one-channel layer is read where green is. Mirrors the
/// GPU preview in `src/develop/gpu/shaders/lens.wgsl` line for line (pixel centres at +0.5, bilinear,
/// edge-clamped).
pub fn correct<P: Px>(src: &Buf<P>, c: &Correction, layer: Layer) -> Buf<P> {
    let n = P::CHANNEL_COUNT as usize;
    let (w, h) = (src.width() as usize, src.height() as usize);
    let (wf, hf) = (w as f32, h as f32);
    let ctr = [c.center[0] * wf, c.center[1] * hf];
    let norm = (ctr[0].max(wf - ctr[0])).hypot(ctr[1].max(hf - ctr[1]));
    // sRGB → linear and back on fine tables (nearest entry: well under a tenth of an 8-bit level).
    const N: usize = 4096;
    let light = layer == Layer::Light;
    let dec: Vec<f32> = if light { (0..N).map(|i| srgb_to_lin(i as f32 / (N - 1) as f32)).collect() } else { vec![] };
    let enc: Vec<u8> =
        if light { (0..N * 4).map(|i| (lin_to_srgb(i as f32 / (N * 4 - 1) as f32) * 255.0).round() as u8).collect() } else { vec![] };
    let raw = src.as_raw();
    let stride = w * n;
    let (wm, hm) = (w as isize - 1, h as isize - 1);
    // Bilinear taps for a position (pixel centres at +0.5, edge-clamped): offsets and weights.
    let taps = |x: f32, y: f32| -> ([usize; 4], [f32; 4]) {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (xi, yi) = (x0 as isize, y0 as isize);
        let (xa, xb) = (xi.clamp(0, wm) as usize * n, (xi + 1).clamp(0, wm) as usize * n);
        let (ya, yb) = (yi.clamp(0, hm) as usize * stride, (yi + 1).clamp(0, hm) as usize * stride);
        ([ya + xa, ya + xb, yb + xa, yb + xb], [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy])
    };
    let tap = |(o, k): &([usize; 4], [f32; 4]), ch: usize| {
        raw[o[0] + ch] as f32 * k[0] + raw[o[1] + ch] as f32 * k[1] + raw[o[2] + ch] as f32 * k[2] + raw[o[3] + ch] as f32 * k[3]
    };
    // The table's scale for channel `ch`: red, green, blue for three channels, green otherwise.
    let scale_of = |ch: usize| if n == 3 { ch } else { 1 };
    let mut out = Buf::<P>::new(w as u32, h as u32);
    out.par_chunks_mut(stride).enumerate().for_each(|(y, row)| {
        let oy = y as f32 + 0.5 - ctr[1];
        let mut v = [0f32; 4];
        for (x, px) in row.chunks_exact_mut(n).enumerate() {
            let ox = x as f32 + 0.5 - ctr[0];
            let m = c.at((ox * ox + oy * oy).sqrt() / norm);
            if (0..n).all(|ch| m[scale_of(ch)] == m[1]) {
                let t = taps(ctr[0] + ox * m[1], ctr[1] + oy * m[1]);
                for (ch, v) in v[..n].iter_mut().enumerate() {
                    *v = tap(&t, ch);
                }
            } else {
                for (ch, v) in v[..n].iter_mut().enumerate() {
                    let s = m[scale_of(ch)];
                    *v = tap(&taps(ctr[0] + ox * s, ctr[1] + oy * s), ch);
                }
            }
            if !light || (m[3] - 1.0).abs() < 1e-5 {
                // No vignetting here (or not light): to linear and back is the identity.
                for (o, v) in px.iter_mut().zip(&v) {
                    *o = v.round().clamp(0.0, 255.0) as u8;
                }
            } else {
                for (o, v) in px.iter_mut().zip(&v) {
                    let l = dec[((v * ((N - 1) as f32 / 255.0) + 0.5) as usize).min(N - 1)] * m[3];
                    *o = enc[((l.clamp(0.0, 1.0) * (N * 4 - 1) as f32 + 0.5) as usize).min(N * 4 - 1)];
                }
            }
        }
    });
    out
}

fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn lin_to_srgb(v: f32) -> f32 {
    let v = v.max(0.0);
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

// ---------- the library's lenses ----------

/// One lens a library was shot with (for filters: "shot with the 85 mm f/1.4").
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct LensUse {
    pub lens: String,
    pub spec: Option<String>,
    /// Bodies it was used on.
    pub cameras: Vec<String>,
    pub photos: u32,
    /// Focal lengths used, mm (min, max).
    pub focal: Option<(f64, f64)>,
}

/// Every lens the photos under `root` name, most used first ("Unknown lens" for the rest).
/// Reads a few kilobytes per photo, in parallel; skips shotseer's own folder and Photos libraries.
pub fn library_lenses(root: &Path) -> Vec<LensUse> {
    let files: Vec<std::path::PathBuf> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| {
            e.file_type().is_file() && matches!(crate::media::classify(e.path()), Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg))
        })
        .map(|e| e.into_path())
        .collect();
    // A raw and its JPEG are one shot: count each group once.
    let mut seen = std::collections::HashSet::new();
    let files: Vec<_> = files.into_iter().filter(|p| seen.insert(p.with_extension("").to_string_lossy().to_lowercase())).collect();
    let found: Vec<exif::FileLens> = files.par_iter().filter_map(|p| exif::read(p)).collect();
    let mut by: std::collections::BTreeMap<String, LensUse> = Default::default();
    for f in found {
        let name = f.lens_model.clone().unwrap_or_else(|| "Unknown lens".into());
        let u = by.entry(name.clone()).or_insert_with(|| LensUse { lens: name, spec: None, cameras: vec![], photos: 0, focal: None });
        u.photos += 1;
        if u.spec.is_none() {
            u.spec = f.lens_spec.map(spec_text);
        }
        if let Some(m) = &f.model
            && !u.cameras.contains(m)
        {
            u.cameras.push(m.clone());
        }
        if let Some(fl) = f.focal {
            u.focal = Some(u.focal.map_or((fl, fl), |(a, b)| (a.min(fl), b.max(fl))));
        }
    }
    let mut v: Vec<LensUse> = by.into_values().collect();
    v.sort_by(|a, b| b.photos.cmp(&a.photos).then(a.lens.cmp(&b.lens)));
    v
}
