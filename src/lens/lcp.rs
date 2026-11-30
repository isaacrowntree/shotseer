//! Lens profiles the owner supplies: Adobe Lens Correction Profiles (`.lcp`), as lens makers ship
//! them for lenses lensfun doesn't know (ADR 0016 addendum). Siftshot reads them as data the owner
//! provides; it never bundles or downloads Adobe's own profiles.
//!
//! An LCP is XMP: `photoshop:CameraProfiles` holds one `rdf:li` per calibration (focal length,
//! aperture, focus distance), each naming the camera, the lens, whether it describes raw files
//! (`CameraRawProfile`) and a `PerspectiveModel` (the "Adobe Camera Model", Lens Profile Creator
//! documentation). Properties come either as elements or as attributes (Adobe's own profiles use
//! `rdf:Description` attributes); both are read.
//!
//! The model, for a point at (u, v) pixels of the *corrected* picture whose long side is D:
//!
//! * x = (u − u₀) / (fx · D), y = (v − v₀) / (fy · D), with u₀ = ImageXCenter · width and
//!   v₀ = ImageYCenter · height (the centre is a fraction of each side, the focal length a fraction
//!   of the long side), r² = x² + y²;
//! * distortion: the recorded point is at (x, y) · (1 + k₁r² + k₂r⁴ + k₃r⁶), k = RadialDistortParam1–3
//!   (tangential terms TangentialDistortParam1–2 aren't radial and are not applied);
//! * lateral CA: `ChromaticRedGreenModel` / `ChromaticBlueGreenModel` map green's *recorded* point
//!   (x_g, y_g, normalised by that model's own focal length) to red's / blue's:
//!   ScaleFactor · (1 + k₁r_g² + k₂r_g⁴ + k₃r_g⁶) · (x_g, y_g); green's own distortion is then the
//!   `ChromaticGreenModel` (falling back to the main one);
//! * vignetting: the recorded light is the true light × (1 + α₁r² + α₂r⁴ + α₃r⁶) on the recorded
//!   picture, α = VignetteModelParam1–3, so the gain is its inverse.
//!
//! That is Siftshot's radial model ([`Radial`]) directly: distortion maps the corrected radius to
//! the recorded one (a multiplier < 1 at the edge for barrel, as Sony's and lensfun's data), and the
//! vignetting gain is a function of the recorded radius.

use super::model::{Curve, Parts, Radial, norm};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One radial model of the Adobe Camera Model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geo {
    /// FocalLengthX / FocalLengthY, as fractions of the image's long side.
    pub fx: f64,
    pub fy: f64,
    /// ImageXCenter / ImageYCenter, as fractions of the width / height.
    pub cx: f64,
    pub cy: f64,
    /// RadialDistortParam1–3, or VignetteModelParam1–3.
    pub k: [f64; 3],
    /// ScaleFactor of a red- or blue-to-green model (1 otherwise).
    pub scale: f64,
}

impl Geo {
    /// 1 + k₁r² + k₂r⁴ + k₃r⁶ at `rho` (a radius in units of the long side).
    pub fn at(&self, rho: f64) -> f64 {
        let r = rho / self.f().max(1e-6);
        let r2 = r * r;
        1.0 + r2 * (self.k[0] + r2 * (self.k[1] + r2 * self.k[2]))
    }
    /// The focal length the radius is normalised by: a radial model needs one, so x and y are
    /// averaged (they're equal in every profile seen).
    fn f(&self) -> f64 {
        (self.fx + self.fy) / 2.0
    }
}

/// One calibration (one `rdf:li`).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// mm.
    pub focal: f64,
    /// f-number (from the APEX ApertureValue).
    pub aperture: Option<f64>,
    /// Metres.
    pub distance: Option<f64>,
    /// The main geometric model.
    pub dist: Option<Geo>,
    /// `ChromaticGreenModel`: green's distortion when CA is corrected.
    pub green: Option<Geo>,
    /// `ChromaticRedGreenModel` (or `ChromaticRedModel`): red relative to green's recorded point.
    pub red: Option<Geo>,
    pub blue: Option<Geo>,
    pub vignette: Option<Geo>,
}

impl Entry {
    fn has_ca(&self) -> bool {
        self.red.is_some() && self.blue.is_some()
    }
}

/// One lens profile: the calibrations of one lens on one camera, for raw files or for the
/// camera's JPEGs. A file can hold several.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// For people: LensPrettyName, else ProfileName, else Lens.
    pub name: String,
    /// The lens as the camera names it in EXIF (`Lens`), what photos are matched on.
    pub lens: String,
    /// The camera it was calibrated on (`Make`, `Model`), if the profile says.
    pub make: Option<String>,
    pub model: Option<String>,
    /// For raw files (`CameraRawProfile` True), else for the camera's own JPEGs.
    pub raw: bool,
    /// SensorFormatFactor (1 = full frame).
    pub crop: f64,
    /// ImageWidth / ImageLength of the calibration frame, ≥ 1 (3:2 when not given).
    pub aspect: f64,
    pub entries: Vec<Entry>,
    /// What in the file couldn't be used ("fisheye model", "tangential distortion").
    pub skipped: Vec<String>,
}

// ---------- parsing ----------

/// The model elements inside an `rdf:li`.
const MODELS: [&str; 8] = [
    "PerspectiveModel",
    "FisheyeModel",
    "ChromaticGreenModel",
    "ChromaticRedGreenModel",
    "ChromaticBlueGreenModel",
    "ChromaticRedModel",
    "ChromaticBlueModel",
    "VignetteModel",
];

#[derive(Debug, Default)]
struct Node {
    name: String,
    props: Vec<(String, String)>,
    children: Vec<usize>,
}

impl Node {
    fn get(&self, k: &str) -> Option<&str> {
        self.props.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.trim())
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite())
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Every profile in an LCP file. Err: it isn't an LCP, or has no calibration Siftshot can use.
pub fn parse(xml: &str) -> Result<Vec<Profile>, String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    // The entries and their models, as a small tree; leaves (properties) become `props`.
    let mut nodes: Vec<Node> = vec![];
    let mut entries: Vec<usize> = vec![];
    // Open elements: (local name, the node it opened).
    let mut open: Vec<(String, Option<usize>)> = vec![];
    let mut text = String::new();
    loop {
        let ev = r.read_event().map_err(|e| format!("not readable XML: {e}"))?;
        match ev {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => {
                let qname = e.name().as_ref().to_string();
                let name = local(&qname).to_string();
                let in_profiles = open.iter().any(|(n, _)| n == "CameraProfiles");
                let current = open.iter().rev().find_map(|(_, n)| *n);
                let opened = if name == "li" && in_profiles && current.is_none() {
                    nodes.push(Node { name: "li".into(), ..Default::default() });
                    entries.push(nodes.len() - 1);
                    Some(nodes.len() - 1)
                } else if let (true, Some(parent)) = (MODELS.contains(&name.as_str()), current) {
                    nodes.push(Node { name: name.clone(), ..Default::default() });
                    let i = nodes.len() - 1;
                    nodes[parent].children.push(i);
                    Some(i)
                } else {
                    None
                };
                // Attributes are properties of the innermost entry or model (rdf:Description and
                // the model elements themselves carry them in Adobe's own files).
                if let Some(target) = opened.or(current) {
                    for a in e.attributes().flatten() {
                        let key = a.key.as_ref().to_string();
                        if key.starts_with("rdf:") || key.starts_with("xmlns") || key.starts_with("xml:") {
                            continue;
                        }
                        let raw = a.value.to_string();
                        let v = quick_xml::escape::unescape(&raw).map(|c| c.into_owned()).unwrap_or(raw);
                        nodes[target].props.push((local(&key).to_string(), v));
                    }
                }
                if matches!(ev, Event::Start(_)) {
                    open.push((name, opened));
                    text.clear();
                }
            }
            Event::Text(t) => text.push_str(t.as_ref()),
            Event::GeneralRef(t) => {
                let n = t.as_ref().to_string();
                text.push_str(match n.as_str() {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                });
            }
            Event::End(_) => {
                let (name, opened) = open.pop().unwrap_or_default();
                if opened.is_none()
                    && let Some(target) = open.iter().rev().find_map(|(_, n)| *n)
                {
                    let v = text.trim();
                    if !v.is_empty() {
                        nodes[target].props.push((name, v.to_string()));
                    }
                }
                text.clear();
            }
            _ => {}
        }
    }
    if entries.is_empty() {
        return Err("no camera profiles in it (not an Adobe lens profile)".into());
    }
    let mut out: Vec<Profile> = vec![];
    for &ei in &entries {
        let li = &nodes[ei];
        let s = |k: &str| li.get(k).filter(|v| !v.is_empty()).map(str::to_string);
        let lens = s("Lens").or_else(|| s("LensPrettyName")).unwrap_or_default();
        let name = s("LensPrettyName").or_else(|| s("ProfileName")).unwrap_or_else(|| lens.clone());
        let raw = s("CameraRawProfile").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
        let crop = li.num("SensorFormatFactor").filter(|c| *c > 0.1).unwrap_or(1.0);
        let aspect = match (li.num("ImageWidth"), li.num("ImageLength")) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => (w / h).max(h / w),
            _ => 1.5,
        };
        let mut skipped = vec![];
        let Some(focal) = li.num("FocalLength").filter(|f| *f > 0.0) else {
            skipped.push("a calibration without a focal length".to_string());
            push(&mut out, name, lens, &s, raw, crop, aspect, None, skipped);
            continue;
        };
        let kids: Vec<&Node> = li.children.iter().map(|&i| &nodes[i]).collect();
        if kids.iter().any(|n| n.name == "FisheyeModel") {
            skipped.push("fisheye model".to_string());
        }
        let persp = kids.iter().find(|n| n.name == "PerspectiveModel");
        let entry = persp.and_then(|p| {
            // A model's focal length and centre default to the perspective model's; its focal
            // length to the 35 mm-equivalent focal length over a full frame's 36 mm long side.
            let f35 = focal * crop / 36.0;
            let geo = |n: &Node, base: Option<&Geo>, vig: bool| -> Geo {
                let p = |k: &str, i: usize| if vig { format!("VignetteModelParam{i}") } else { format!("{k}{i}") };
                let fx = n.num("FocalLengthX").or(base.map(|b| b.fx)).unwrap_or(f35);
                Geo {
                    fx,
                    fy: n.num("FocalLengthY").or(base.map(|b| b.fy)).unwrap_or(fx),
                    cx: n.num("ImageXCenter").or(base.map(|b| b.cx)).unwrap_or(0.5),
                    cy: n.num("ImageYCenter").or(base.map(|b| b.cy)).unwrap_or(0.5),
                    k: [1, 2, 3].map(|i| n.num(&p("RadialDistortParam", i)).unwrap_or(0.0)),
                    scale: n.num("ScaleFactor").filter(|s| *s > 0.0).unwrap_or(1.0),
                }
            };
            let main = geo(p, None, false);
            if ["TangentialDistortParam1", "TangentialDistortParam2"].iter().any(|k| p.num(k).is_some_and(|v| v != 0.0)) {
                skipped.push("tangential distortion".to_string());
            }
            let sub: Vec<&Node> = p.children.iter().map(|&i| &nodes[i]).collect();
            let model = |names: &[&str], vig: bool| sub.iter().find(|n| names.contains(&n.name.as_str())).map(|n| geo(n, Some(&main), vig));
            let has_dist = (1..=3).any(|i| p.get(&format!("RadialDistortParam{i}")).is_some());
            Some(Entry {
                focal,
                aperture: li.num("ApertureValue").map(|av| 2f64.powf(av / 2.0)).filter(|a| a.is_finite() && *a > 0.5),
                distance: li.num("FocusDistance").filter(|d| *d > 0.0),
                dist: has_dist.then_some(main),
                green: model(&["ChromaticGreenModel"], false),
                red: model(&["ChromaticRedGreenModel", "ChromaticRedModel"], false),
                blue: model(&["ChromaticBlueGreenModel", "ChromaticBlueModel"], false),
                vignette: model(&["VignetteModel"], true),
            })
        });
        if entry.is_none() && !skipped.iter().any(|s| s == "fisheye model") {
            skipped.push("a calibration without a perspective model".to_string());
        }
        push(&mut out, name, lens, &s, raw, crop, aspect, entry, skipped);
    }
    out.retain(|p| !p.entries.is_empty());
    if out.is_empty() {
        return Err("no calibration Siftshot can use (fisheye profiles aren't supported)".into());
    }
    if let Some(p) = out.iter().find(|p| p.lens.trim().is_empty()) {
        return Err(format!("the profile “{}” doesn't name its lens", p.name));
    }
    Ok(out)
}

/// Add an entry to the profile with the same identity (lens, camera, raw or not), or a new one.
#[allow(clippy::too_many_arguments)]
fn push(
    out: &mut Vec<Profile>,
    name: String,
    lens: String,
    s: &dyn Fn(&str) -> Option<String>,
    raw: bool,
    crop: f64,
    aspect: f64,
    entry: Option<Entry>,
    skipped: Vec<String>,
) {
    let (make, model) = (s("Make"), s("Model"));
    let i = match out.iter().position(|p| p.lens == lens && p.raw == raw && p.make == make && p.model == model) {
        Some(i) => i,
        None => {
            out.push(Profile { name, lens, make, model, raw, crop, aspect, entries: vec![], skipped: vec![] });
            out.len() - 1
        }
    };
    let p = &mut out[i];
    p.entries.extend(entry);
    for s in skipped {
        if !p.skipped.contains(&s) {
            p.skipped.push(s);
        }
    }
}

// ---------- matching ----------

fn norm_name(s: &str, maker: &str) -> String {
    super::lensfun::normalize(s, maker)
}

/// The same lens: equal names after [`super::lensfun::normalize`], or equal once a maker the
/// photo names ("Viltrox", "Sony") is dropped from the front of either.
fn same_lens(profile: &str, photo: &str, makers: &[&str]) -> bool {
    if profile.trim().is_empty() || photo.trim().is_empty() {
        return false;
    }
    norm_name(profile, "") == norm_name(photo, "") || makers.iter().any(|m| !m.is_empty() && norm_name(profile, m) == norm_name(photo, m))
}

/// The best of `profiles` for this photo's lens, for raw files (`raw`) or camera-rendered
/// pictures: the lens must match; a profile made on the same camera beats one made on another
/// body of the same sensor format (as Lightroom does: a lens maker usually calibrates on one body).
pub fn find<'a>(profiles: &'a [Profile], f: &super::exif::FileLens, raw: bool) -> Option<&'a Profile> {
    let lens = f.lens_model.as_deref()?;
    let first_word = lens.split_whitespace().next().unwrap_or("");
    let makers: Vec<&str> = [f.lens_make.as_deref(), f.make.as_deref(), Some(first_word)].into_iter().flatten().collect();
    let crop = photo_crop(f);
    profiles
        .iter()
        .filter(|p| p.raw == raw && (same_lens(&p.lens, lens, &makers) || same_lens(&p.name, lens, &makers)))
        .filter_map(|p| {
            let same_camera = match (&p.make, &p.model, &f.make, &f.model) {
                (Some(pm), Some(pd), Some(m), Some(d)) => m.trim().eq_ignore_ascii_case(pm.trim()) && norm_name(d, "") == norm_name(pd, ""),
                _ => false,
            };
            let same_format = crop.is_none_or(|c| (c - p.crop).abs() < 0.15);
            match (same_camera, same_format) {
                (true, _) => Some((2, p)),
                (false, true) => Some((1, p)),
                _ => None,
            }
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.entries.len().cmp(&b.1.entries.len())).then(b.1.lens.cmp(&a.1.lens)))
        .map(|(_, p)| p)
}

/// The photo's crop factor from its 35 mm-equivalent focal length, when it says.
pub fn photo_crop(f: &super::exif::FileLens) -> Option<f64> {
    f.focal_35.zip(f.focal).map(|(f35, fl)| f35 / fl).filter(|c| c.is_finite() && *c > 0.3 && *c < 10.0)
}

// ---------- the model for one photo ----------

impl Profile {
    /// Radius 1 of Siftshot's model (the photo's farthest corner) in units of the calibration
    /// frame's long side, for a photo of crop factor `crop` (a smaller sensor sees less of it).
    fn unit(&self, center: [f64; 2], crop: Option<f64>) -> f64 {
        norm(1.0, 1.0 / self.aspect, center) * self.crop / crop.unwrap_or(self.crop)
    }

    /// The profile at this focal length, aperture and focus distance (None: unknown, taken as far)
    /// for a photo of crop factor `crop`, with the parts asked for; and which parts it covers.
    /// Distortion and CA: the calibration nearest the focus distance at each focal length, linear
    /// between the two focal lengths around the photo's (as the lensfun path). Vignetting:
    /// inverse-distance weighting over focal length, aperture (in stops) and distance, an exact
    /// match winning (as lensfun interpolates vignetting).
    pub fn radial(
        &self,
        focal: f64,
        aperture: Option<f64>,
        distance: Option<f64>,
        crop: Option<f64>,
        parts: Parts,
    ) -> Option<(Radial, Parts)> {
        let lf = |x: f64| x.max(1e-3).ln();
        let far = 1000.0;
        // Per focal length, the geometric calibration nearest the focus distance.
        let mut by_focal: Vec<(f64, &Entry)> = vec![];
        for e in self.entries.iter().filter(|e| e.dist.is_some() || e.green.is_some()) {
            let gap = |e: &Entry| (lf(e.distance.unwrap_or(far)) - lf(distance.unwrap_or(far))).abs();
            match by_focal.iter_mut().find(|(f, _)| (f - e.focal).abs() < 0.01) {
                Some(slot) if gap(e) < gap(slot.1) => slot.1 = e,
                Some(_) => {}
                None => by_focal.push((e.focal, e)),
            }
        }
        let geo = super::lensfun::bracket(&by_focal, focal);
        let dist_on =
            parts.distortion && geo.as_ref().is_some_and(|(a, b, _)| a.dist.or(a.green).is_some() && b.dist.or(b.green).is_some());
        let ca_on = parts.ca && geo.as_ref().is_some_and(|(a, b, _)| a.has_ca() && b.has_ca());
        let vigs: Vec<&Entry> = self.entries.iter().filter(|e| e.vignette.is_some()).collect();
        let vig_on = parts.vignetting && !vigs.is_empty();
        let center = geo
            .as_ref()
            .and_then(|(a, _, _)| a.dist.or(a.green))
            .or_else(|| vigs.first().and_then(|e| e.vignette))
            .map(|g| [g.cx.clamp(0.0, 1.0), g.cy.clamp(0.0, 1.0)])
            .unwrap_or([0.5, 0.5]);
        let unit = self.unit(center, crop);
        let d = (dist_on || ca_on).then(|| {
            let (a, b, t) = geo.clone().expect("checked above");
            let one = |e: &Entry, rho: f64| -> [f64; 3] {
                // Green's distortion: its own model when CA is corrected (Adobe's), else the main one.
                let g = if ca_on { e.green.or(e.dist) } else { e.dist.or(e.green) };
                let mg = match (dist_on, g) {
                    (true, Some(g)) => g.at(rho),
                    _ => 1.0,
                };
                let rg = rho * mg; // green's recorded radius
                let (kr, kb) = match (ca_on, e.red, e.blue) {
                    (true, Some(r), Some(b)) => (r.scale * r.at(rg), b.scale * b.at(rg)),
                    _ => (1.0, 1.0),
                };
                [mg * kr, mg, mg * kb]
            };
            Curve::sample(256, 1.6, |rr| {
                let (x, y) = (one(a, rr * unit), one(b, rr * unit));
                std::array::from_fn(|c| x[c] * (1.0 - t) + y[c] * t)
            })
        });
        let v = vig_on.then(|| {
            let ws: Vec<(f64, Geo)> = vigs
                .iter()
                .map(|e| {
                    let stops = match (e.aperture, aperture) {
                        (Some(x), Some(y)) => 2.0 * (lf(x) - lf(y)) / 2f64.ln(),
                        _ => 0.0,
                    };
                    let gap = ((lf(e.focal) - lf(focal)) * 4.0)
                        .hypot(stops)
                        .hypot(0.1 * (lf(e.distance.unwrap_or(far)) - lf(distance.unwrap_or(far))));
                    (gap, e.vignette.expect("filtered"))
                })
                .collect();
            let exact = ws.iter().find(|(g, _)| *g < 1e-6).map(|(_, v)| *v);
            Curve::sample(256, 1.6, |rr| {
                let gain = |v: &Geo| 1.0 / v.at(rr * unit).max(0.05);
                match &exact {
                    Some(v) => [gain(v)],
                    None => {
                        let (mut acc, mut wsum) = (0.0, 0.0);
                        for (g, v) in &ws {
                            let w = 1.0 / g.powf(3.5);
                            acc += w * gain(v);
                            wsum += w;
                        }
                        [acc / wsum]
                    }
                }
            })
        });
        let r = Radial { center, dist: d, vig: v };
        (!r.is_identity()).then_some((r, Parts { distortion: dist_on, vignetting: vig_on, ca: ca_on }))
    }
}

// ---------- the owner's profiles folder ----------

/// Where the owner's lens profiles are kept: `SIFTSHOT_LENS_PROFILES`, else beside the settings
/// under a test instance, else `<data>/siftshot/lens-profiles`.
pub fn profiles_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SIFTSHOT_LENS_PROFILES") {
        return d.into();
    }
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() {
        return crate::config::Settings::path().with_file_name("lens-profiles");
    }
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("siftshot").join("lens-profiles")
}

/// A profile file in the folder and what it holds.
#[derive(Debug, Clone)]
pub struct Stored {
    pub file: PathBuf,
    pub profiles: Vec<Profile>,
}

/// A profile file is a few kilobytes; anything this large isn't one.
const MAX_BYTES: u64 = 8 << 20;

/// Read and parse one `.lcp` file.
pub fn read(path: &Path) -> Result<Vec<Profile>, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len > MAX_BYTES {
        return Err(format!("{} is too large to be a lens profile", path.display()));
    }
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&String::from_utf8_lossy(&b))
}

/// Every `.lcp` in `dir` that parses, by file name.
pub fn load_dir(dir: &Path) -> Vec<Stored> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lcp")))
        .collect();
    files.sort();
    files.into_iter().filter_map(|file| read(&file).ok().map(|profiles| Stored { file, profiles })).collect()
}

type Listing = Vec<(PathBuf, u64, Option<std::time::SystemTime>)>;
static CACHE: Mutex<Option<(PathBuf, Listing, Arc<Vec<Profile>>)>> = Mutex::new(None);

/// The owner's profiles (parsed again only when the folder's files change).
pub fn installed() -> Arc<Vec<Profile>> {
    let dir = profiles_dir();
    let listing: Listing = {
        let mut v: Listing = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((e.path(), m.len(), m.modified().ok()))
            })
            .filter(|(p, _, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lcp")))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((d, l, p)) = c.as_ref()
        && *d == dir
        && *l == listing
    {
        return p.clone();
    }
    let profiles = Arc::new(load_dir(&dir).into_iter().flat_map(|s| s.profiles).collect::<Vec<_>>());
    *c = Some((dir, listing, profiles.clone()));
    profiles
}

/// What [`add`] did (or would do).
#[derive(Debug, Clone)]
pub struct Added {
    /// The copy in the profiles folder.
    pub file: PathBuf,
    pub profiles: Vec<Profile>,
    /// The same file was already there: nothing copied.
    pub already: bool,
}

/// Check `src` is a lens profile Siftshot can use and copy it into `dir` under its own name
/// (nothing is written in a dry run). A different file of the same name is refused.
pub fn add(src: &Path, dir: &Path, dry_run: bool) -> Result<Added, String> {
    let profiles = read(src)?;
    let name = src.file_name().ok_or_else(|| format!("{} has no file name", src.display()))?;
    let mut file = dir.join(name);
    if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("lcp")) {
        file.set_extension("lcp");
    }
    let bytes = std::fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if file.is_file() {
        if std::fs::read(&file).is_ok_and(|b| b == bytes) {
            return Ok(Added { file, profiles, already: true });
        }
        return Err(format!(
            "you already have a different lens profile called {}: remove it first (`siftshot lens remove-profile`)",
            file.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    if !dry_run {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        crate::records::write_atomic(&file, &bytes).map_err(|e| format!("writing {}: {e:#}", file.display()))?;
    }
    Ok(Added { file, profiles, already: false })
}

/// The stored file `which` names: its number in [`load_dir`]'s order (from 1), its file name, or
/// its file name without `.lcp`.
pub fn find_stored<'a>(stored: &'a [Stored], which: &str) -> Option<&'a Stored> {
    let w = which.trim();
    if let Ok(n) = w.parse::<usize>()
        && (1..=stored.len()).contains(&n)
    {
        return Some(&stored[n - 1]);
    }
    stored.iter().find(|s| {
        let name = s.file.file_name().unwrap_or_default().to_string_lossy();
        let stem = s.file.file_stem().unwrap_or_default().to_string_lossy();
        name.eq_ignore_ascii_case(w) || stem.eq_ignore_ascii_case(w)
    })
}
