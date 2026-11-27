//! The lensfun lens database (https://lensfun.github.io, database CC BY-SA 3.0), downloaded as
//! the "lens-profiles" component at its newest version (ADR 0003, ADR 0016). Only the XML data is
//! used: the models are re-implemented here from lensfun's documentation (`libs/lensfun/
//! modifier.cpp` explains the coordinate systems), no lensfun code is shipped.
//!
//! Coordinate systems (lensfun `modifier.cpp`): distortion and TCA models ("ptlens", "poly3",
//! "poly5", "linear") use Hugin's, where r = 1 is half the shorter side of the *calibration*
//! sensor; vignetting ("pa") uses r = 1 at its corner. Both map the corrected (undistorted) radius
//! to the recorded one, and TCA maps green's recorded radius to red's / blue's.

use super::model::{Curve, Radial};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The component id (see `components.rs`).
pub const COMPONENT: &str = "lens-profiles";
/// Where the data comes from.
pub const REPO: &str = "lensfun/lensfun";
pub const DB_DIR: &str = "data/db/";

#[derive(Debug, Clone, PartialEq)]
enum Dist {
    PtLens(f64, f64, f64),
    Poly3(f64),
    Poly5(f64, f64),
}

#[derive(Debug, Clone, PartialEq)]
enum Tca {
    Linear(f64, f64),
    /// (vr, cr, br), (vb, cb, bb)
    Poly3([f64; 3], [f64; 3]),
}

#[derive(Debug, Clone, PartialEq)]
struct Vig {
    focal: f64,
    aperture: f64,
    distance: f64,
    k: [f64; 3],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lens {
    pub maker: String,
    pub models: Vec<String>,
    pub mounts: Vec<String>,
    pub crop: f64,
    pub aspect: f64,
    center: [f64; 2],
    dist: Vec<(f64, Dist)>,
    tca: Vec<(f64, Tca)>,
    vig: Vec<Vig>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Camera {
    pub maker: String,
    pub model: String,
    pub crop: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Db {
    pub lenses: Vec<Lens>,
    pub cameras: Vec<Camera>,
}

/// "FE 85mm F1.4 GM", "Sony FE 85mm f/1.4 GM" and "fe 85 mm f/1.4 gm" are the same lens; nothing
/// fuzzier counts (a wrong profile is worse than none).
pub fn normalize(s: &str, maker: &str) -> String {
    let mut s = s.to_lowercase();
    let maker = maker.to_lowercase();
    if !maker.is_empty()
        && let Some(rest) = s.strip_prefix(maker.as_str())
    {
        s = rest.to_string();
    }
    s.replace("f/", "f").chars().filter(|c| !c.is_whitespace()).collect()
}

fn f(a: &quick_xml::events::BytesStart, name: &str) -> Option<f64> {
    s(a, name).and_then(|v| v.trim().parse().ok()).filter(|v: &f64| v.is_finite())
}
fn s(a: &quick_xml::events::BytesStart, name: &str) -> Option<String> {
    a.attributes().flatten().find(|x| x.key.as_ref() == name).map(|x| x.value.to_string())
}

impl Db {
    /// Every `*.xml` in `dir`. Files that don't parse are skipped.
    pub fn load(dir: &Path) -> Db {
        let mut db = Db::default();
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
            .collect();
        files.sort();
        for p in files {
            if let Ok(text) = std::fs::read_to_string(&p) {
                db.add(&text);
            }
        }
        db
    }

    /// Add one lensfun XML file's lenses and cameras.
    pub fn add(&mut self, xml: &str) {
        use quick_xml::events::Event;
        let mut r = quick_xml::Reader::from_str(xml);
        let (mut lens, mut cam): (Option<Lens>, Option<Camera>) = (None, None);
        let mut path: Vec<String> = vec![];
        let mut text = String::new();
        let mut lang_tagged = false;
        loop {
            let ev = match r.read_event() {
                Ok(e) => e,
                Err(_) => return,
            };
            match ev {
                Event::Eof => break,
                Event::Start(ref e) | Event::Empty(ref e) => {
                    let name = e.name().as_ref().to_string();
                    let empty = matches!(ev, Event::Empty(_));
                    match name.as_str() {
                        "lens" if !empty => lens = Some(Lens { crop: 1.0, aspect: 1.5, center: [0.5, 0.5], ..Default::default() }),
                        "camera" if !empty => cam = Some(Camera { crop: 1.0, ..Default::default() }),
                        "center" => {
                            if let Some(l) = lens.as_mut() {
                                // lensfun's centre is relative to the shorter half-side; a small
                                // shift. Applied as a fraction of the frame (landscape 3:2).
                                let (x, y) = (f(e, "x").unwrap_or(0.0), f(e, "y").unwrap_or(0.0));
                                l.center = [0.5 + x / (2.0 * l.aspect), 0.5 + y / 2.0];
                            }
                        }
                        "distortion" => {
                            if let (Some(l), Some(fl)) = (lens.as_mut(), f(e, "focal")) {
                                let z = |k| f(e, k).unwrap_or(0.0);
                                let m = match s(e, "model").as_deref() {
                                    Some("ptlens") => Some(Dist::PtLens(z("a"), z("b"), z("c"))),
                                    Some("poly3") => Some(Dist::Poly3(z("k1"))),
                                    Some("poly5") => Some(Dist::Poly5(z("k1"), z("k2"))),
                                    _ => None,
                                };
                                if let Some(m) = m {
                                    l.dist.push((fl, m));
                                }
                            }
                        }
                        "tca" => {
                            if let (Some(l), Some(fl)) = (lens.as_mut(), f(e, "focal")) {
                                let z = |k, d| f(e, k).unwrap_or(d);
                                let m = match s(e, "model").as_deref() {
                                    Some("linear") => Some(Tca::Linear(z("kr", 1.0), z("kb", 1.0))),
                                    Some("poly3") => Some(Tca::Poly3(
                                        [z("vr", 1.0), z("cr", 0.0), z("br", 0.0)],
                                        [z("vb", 1.0), z("cb", 0.0), z("bb", 0.0)],
                                    )),
                                    _ => None,
                                };
                                if let Some(m) = m {
                                    l.tca.push((fl, m));
                                }
                            }
                        }
                        "vignetting" => {
                            if let (Some(l), Some(fl), Some(ap), Some("pa")) =
                                (lens.as_mut(), f(e, "focal"), f(e, "aperture"), s(e, "model").as_deref())
                            {
                                let z = |k| f(e, k).unwrap_or(0.0);
                                l.vig.push(Vig {
                                    focal: fl,
                                    aperture: ap,
                                    distance: f(e, "distance").unwrap_or(1000.0),
                                    k: [z("k1"), z("k2"), z("k3")],
                                });
                            }
                        }
                        _ => {}
                    }
                    if !empty {
                        lang_tagged = s(e, "lang").is_some();
                        path.push(name);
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
                    let name = path.pop().unwrap_or_default();
                    let v = text.trim().to_string();
                    let parent = path.last().map(String::as_str);
                    match (parent, name.as_str()) {
                        (Some("lens"), "maker") if !lang_tagged => {
                            if let Some(l) = lens.as_mut() {
                                l.maker = v;
                            }
                        }
                        (Some("lens"), "model") => {
                            if let Some(l) = lens.as_mut() {
                                l.models.push(v);
                            }
                        }
                        (Some("lens"), "mount") => {
                            if let Some(l) = lens.as_mut() {
                                l.mounts.push(v);
                            }
                        }
                        (Some("lens"), "cropfactor") => {
                            if let (Some(l), Ok(c)) = (lens.as_mut(), v.parse::<f64>()) {
                                l.crop = c;
                            }
                        }
                        (Some("lens"), "aspect-ratio") => {
                            let a = match v.split_once(':') {
                                Some((x, y)) => x.trim().parse::<f64>().ok().zip(y.trim().parse::<f64>().ok()).map(|(x, y)| x / y),
                                None => v.parse().ok(),
                            };
                            if let (Some(l), Some(a)) = (lens.as_mut(), a.filter(|a| a.is_finite() && *a > 0.0)) {
                                l.aspect = a.max(1.0 / a);
                            }
                        }
                        (Some("camera"), "maker") if !lang_tagged => {
                            if let Some(c) = cam.as_mut() {
                                c.maker = v;
                            }
                        }
                        (Some("camera"), "model") if !lang_tagged => {
                            if let Some(c) = cam.as_mut() {
                                c.model = v;
                            }
                        }
                        (Some("camera"), "cropfactor") => {
                            if let (Some(c), Ok(x)) = (cam.as_mut(), v.parse::<f64>()) {
                                c.crop = x;
                            }
                        }
                        (_, "lens") => {
                            if let Some(l) = lens.take()
                                && !l.models.is_empty()
                            {
                                self.lenses.push(l);
                            }
                        }
                        (_, "camera") => {
                            if let Some(c) = cam.take()
                                && !c.model.is_empty()
                            {
                                self.cameras.push(c);
                            }
                        }
                        _ => {}
                    }
                    lang_tagged = false;
                    text.clear();
                }
                _ => {}
            }
        }
    }

    /// The camera's crop factor, if lensfun knows the body.
    pub fn camera_crop(&self, make: &str, model: &str) -> Option<f64> {
        let (mk, md) = (make.trim().to_lowercase(), model.trim().to_lowercase());
        self.cameras.iter().find(|c| mk.starts_with(&c.maker.to_lowercase()) && c.model.to_lowercase() == md).map(|c| c.crop)
    }

    /// The lens with exactly this name (after [`normalize`]), from this maker if known. Several
    /// calibrations (full frame, APS-C): the one whose crop is nearest the camera's.
    pub fn find(&self, lens_make: Option<&str>, model: &str, crop: f64) -> Option<&Lens> {
        let mk = lens_make.unwrap_or("").to_lowercase();
        self.lenses
            .iter()
            .filter(|l| mk.is_empty() || mk.starts_with(&l.maker.to_lowercase()) || l.maker.to_lowercase().starts_with(&mk))
            .filter(|l| {
                let want = normalize(model, &l.maker);
                l.models.iter().any(|m| normalize(m, &l.maker) == want)
            })
            .min_by(|a, b| (a.crop - crop).abs().total_cmp(&(b.crop - crop).abs()))
    }
}

/// Linear interpolation between the two calibrations bracketing `focal` (nearest if outside).
fn bracket<T: Clone>(list: &[(f64, T)], focal: f64) -> Option<(T, T, f64)> {
    let mut v: Vec<&(f64, T)> = list.iter().collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let first = v.first()?;
    if focal <= first.0 {
        return Some((first.1.clone(), first.1.clone(), 0.0));
    }
    for w in v.windows(2) {
        if focal >= w[0].0 && focal <= w[1].0 {
            let t = (focal - w[0].0) / (w[1].0 - w[0].0).max(1e-9);
            return Some((w[0].1.clone(), w[1].1.clone(), t));
        }
    }
    let last = v.last()?;
    Some((last.1.clone(), last.1.clone(), 0.0))
}

fn dist_ratio(m: &Dist, r: f64) -> f64 {
    match *m {
        Dist::PtLens(a, b, c) => a * r * r * r + b * r * r + c * r + 1.0 - a - b - c,
        Dist::Poly3(k1) => 1.0 - k1 + k1 * r * r,
        Dist::Poly5(k1, k2) => 1.0 + k1 * r * r + k2 * r.powi(4),
    }
}

fn tca_ratio(m: &Tca, r: f64) -> (f64, f64) {
    match m {
        Tca::Linear(kr, kb) => (*kr, *kb),
        Tca::Poly3(rr, bb) => (rr[0] + rr[1] * r + rr[2] * r * r, bb[0] + bb[1] * r + bb[2] * r * r),
    }
}

/// Which parts of the profile to use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parts {
    pub distortion: bool,
    pub vignetting: bool,
    pub ca: bool,
}

impl Lens {
    /// The profile at this focal length and aperture, for a camera of crop factor `crop`.
    /// Vignetting needs the aperture; distance is taken as far (lensfun's 1000 m entries).
    pub fn radial(&self, focal: f64, aperture: Option<f64>, crop: f64, parts: Parts) -> Option<Radial> {
        // R (1 = half-diagonal of the photo) → Hugin r and the vignetting r (lensfun modifier.cpp).
        let hugin = self.crop * self.aspect.hypot(1.0) / crop;
        let vigr = self.crop / crop;
        let dist = parts.distortion.then(|| bracket(&self.dist, focal)).flatten();
        let tca = parts.ca.then(|| bracket(&self.tca, focal)).flatten();
        let d = (dist.is_some() || tca.is_some()).then(|| {
            Curve::sample(256, 1.6, |rr| {
                let r = rr * hugin;
                let g = match &dist {
                    Some((a, b, t)) => dist_ratio(a, r) * (1.0 - t) + dist_ratio(b, r) * t,
                    None => 1.0,
                };
                let rd = r * g; // green's recorded radius (Hugin units)
                let (kr, kb) = match &tca {
                    Some((a, b, t)) => {
                        let (ar, ab) = tca_ratio(a, rd);
                        let (br, bb) = tca_ratio(b, rd);
                        (ar * (1.0 - t) + br * t, ab * (1.0 - t) + bb * t)
                    }
                    None => (1.0, 1.0),
                };
                [g * kr, g, g * kb]
            })
        });
        let v = match (parts.vignetting, aperture) {
            (true, Some(ap)) if !self.vig.is_empty() => {
                // Inverse-distance weighting over (focal, aperture in stops, distance in log),
                // as lensfun interpolates vignetting; an exact match wins outright.
                let lf = |x: f64| x.max(1e-3).ln();
                let ks: Vec<(f64, [f64; 3])> = self
                    .vig
                    .iter()
                    .map(|c| {
                        let d = ((lf(c.focal) - lf(focal)) * 4.0)
                            .hypot(2.0 * (lf(c.aperture) - lf(ap)) / 2f64.ln())
                            .hypot(0.1 * (lf(c.distance) - lf(1000.0)));
                        (d, c.k)
                    })
                    .collect();
                let k = match ks.iter().find(|(d, _)| *d < 1e-6) {
                    Some((_, k)) => *k,
                    None => {
                        let (mut acc, mut wsum) = ([0.0; 3], 0.0);
                        for (d, k) in &ks {
                            let w = 1.0 / d.powf(3.5);
                            wsum += w;
                            for i in 0..3 {
                                acc[i] += w * k[i];
                            }
                        }
                        acc.map(|a| a / wsum)
                    }
                };
                Some(Curve::sample(256, 1.6, |rr| {
                    let r2 = (rr * vigr).powi(2);
                    let fall = 1.0 + r2 * (k[0] + r2 * (k[1] + r2 * k[2]));
                    [1.0 / fall.max(0.05)]
                }))
            }
            _ => None,
        };
        let r = Radial { center: self.center, dist: d, vig: v };
        (!r.is_identity()).then_some(r)
    }
}

// ---------- the installed component ----------

static CACHE: Mutex<Option<(String, Arc<Db>)>> = Mutex::new(None);

/// The installed database (loaded once per installed version), or None when the component isn't
/// installed: corrections then come from the files alone.
pub fn installed() -> Option<Arc<Db>> {
    let inst = crate::components::installed(COMPONENT)?;
    let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((v, db)) = c.as_ref()
        && *v == inst.version
    {
        return Some(db.clone());
    }
    let db = Arc::new(Db::load(&crate::components::dir(COMPONENT)));
    *c = Some((inst.version, db.clone()));
    Some(db)
}

/// Git's blob id of a file: SHA-1 of `blob <len>\0` + content. GitHub publishes it for every file
/// in a commit's tree, so it is the checksum a download from that commit is verified against.
pub fn git_blob_sha1(p: &Path) -> std::io::Result<String> {
    use sha1::Digest;
    let b = std::fs::read(p)?;
    let mut h = sha1::Sha1::new();
    h.update(format!("blob {}\0", b.len()).as_bytes());
    h.update(&b);
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// From a GitHub tree listing (`git/trees/<commit>?recursive=1`): the database files to fetch,
/// as (url, saved name, "git-sha1:<blob id>") and their total size.
pub fn files_from_tree(tree: &serde_json::Value, commit: &str) -> (Vec<(String, String, Option<String>)>, u64) {
    let mut files = vec![];
    let mut size = 0;
    for e in tree["tree"].as_array().into_iter().flatten() {
        let Some(path) = e["path"].as_str() else { continue };
        let Some(name) = path.strip_prefix(DB_DIR) else { continue };
        if e["type"].as_str() != Some("blob") || !name.ends_with(".xml") || name.contains('/') {
            continue;
        }
        let Some(sha) = e["sha"].as_str() else { continue };
        size += e["size"].as_u64().unwrap_or(0);
        files.push((
            format!("https://raw.githubusercontent.com/{REPO}/{commit}/{path}"),
            name.to_string(),
            Some(format!("git-sha1:{sha}")),
        ));
    }
    (files, size)
}
