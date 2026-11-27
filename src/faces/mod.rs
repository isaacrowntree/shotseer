//! Faces for culling: where the faces are, whether their eyes are open, and whether the face
//! itself is sharp (ADR 0006).
//!
//! Two engines report the same things. On Windows and Linux: ONNX Runtime with OpenCV Zoo's
//! YuNet detector (MIT) and MediaPipe's Face Mesh V2 + blendshape models (Apache-2.0), downloaded
//! as the `face-models` component. On macOS: Apple's Vision framework (`vision.rs`), built in, so
//! face checks are on with nothing to install (`SIFTSHOT_FACES=onnx` runs the ONNX engine there
//! instead, given the runtime and models in `SIFTSHOT_MODELS`, for comparing engines).
//!
//! An engine reports faces with eye centres, a nose point and an eye-closure measure; this
//! module picks the main subjects, looks again at small faces in a higher-resolution decode,
//! and measures face sharpness from the eye and nose points (so a second engine measures the
//! same region).

use image::{GrayImage, RgbImage};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The face-models component's files (Windows, Linux).
pub const YUNET_FILE: &str = "face_detection_yunet.onnx";
pub const MESH_FILE: &str = "face_landmarks.onnx";
pub const BLEND_FILE: &str = "face_blendshapes.onnx";

mod onnx;
#[cfg(target_os = "macos")]
pub mod vision;

/// One face in a photo. Coordinates are fractions of the upright image's width / height.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Detector confidence, 0..1.
    pub score: f32,
    /// Where the nose sits between the eyes along the eye line: 0.5 facing the camera,
    /// towards 0 or 1 (or beyond) as the head turns into profile.
    pub turn: f32,
    /// How closed the eyes are, 0 (wide open) .. 1 (shut), the more open of the two eyes;
    /// None when the face is too small or too far turned to judge.
    pub closed: Option<f32>,
    /// Eye aspect ratio (lid opening / eye width), the mean of both eyes: kept to compare engines.
    pub ear: Option<f32>,
    /// Laplacian energy of the face (eyes to mouth) resampled to [`SHARP_PX`]; None if too small.
    pub sharpness: Option<f32>,
    /// Inter-ocular distance in the pixels that were analysed (how much detail there was).
    pub eye_px: f32,
    /// Head pitch in degrees, positive looking down (eyes then read as closed: see [`LOOKING_DOWN`]).
    #[serde(default)]
    pub pitch: Option<f32>,
    /// The engine's own face capture quality, 0..1 (Apple Vision: lit, sharp, centred).
    #[serde(default)]
    pub quality: Option<f32>,
}

/// The faces of one photo, and which engine found them (results from another engine or an
/// older version are measured again: ADR 0001).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FaceSet {
    pub engine: String,
    pub faces: Vec<Face>,
}

/// What an engine reports, in the pixels of the image it was given.
#[derive(Debug, Clone)]
pub struct RawFace {
    /// Box: x, y, w, h.
    pub rect: [f32; 4],
    pub score: f32,
    /// Subject's right eye (image left), subject's left eye, nose tip.
    pub eye_r: [f32; 2],
    pub eye_l: [f32; 2],
    pub nose: [f32; 2],
    /// Eye closure 0..1 (subject's right, left), when the engine could measure it.
    pub closed: Option<[f32; 2]>,
    /// Eye aspect ratios (right, left).
    pub ear: Option<[f32; 2]>,
    /// Head pitch (degrees, positive looking down) and yaw, when the engine estimates them.
    pub pitch: Option<f32>,
    pub yaw: Option<f32>,
    /// The engine's face capture quality, 0..1.
    pub quality: Option<f32>,
}

/// Whole-picture scores that some engines give (Apple Vision on macOS); absent elsewhere, so the
/// ranking terms that use them are off there (ADR 0001: degrade, don't fork).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Scene {
    /// Apple's overall aesthetics score, -1..1 (macOS 15+).
    pub aesthetic: Option<f32>,
    /// A technically fine but forgettable picture (screenshot, receipt, documentation).
    pub utility: Option<bool>,
    /// Feature print for similarity between photos.
    pub print: Option<Print>,
}

/// A unit-length feature vector stored as signed bytes (768 bytes for Vision's print).
#[derive(Debug, Clone, PartialEq)]
pub struct Print(pub Vec<i8>);

impl Print {
    pub fn from_f32(v: &[f32]) -> Option<Print> {
        let m = v.iter().fold(0f32, |m, x| m.max(x.abs()));
        if v.is_empty() || m <= 0.0 || !m.is_finite() {
            return None;
        }
        Some(Print(v.iter().map(|x| (x / m * 127.0).round() as i8).collect()))
    }
    /// Cosine similarity, 1 for the same picture.
    pub fn similarity(&self, o: &Print) -> f32 {
        if self.0.len() != o.0.len() {
            return 0.0;
        }
        let (mut d, mut a, mut b) = (0f32, 0f32, 0f32);
        for (x, y) in self.0.iter().zip(&o.0) {
            let (x, y) = (*x as f32, *y as f32);
            d += x * y;
            a += x * x;
            b += y * y;
        }
        if a <= 0.0 || b <= 0.0 { 0.0 } else { d / (a.sqrt() * b.sqrt()) }
    }
}

impl Serialize for Print {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let hex: String = self.0.iter().map(|b| format!("{:02x}", *b as u8)).collect();
        s.serialize_str(&hex)
    }
}

impl<'de> Deserialize<'de> for Print {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Print, D::Error> {
        let s = String::deserialize(d)?;
        (0..s.len() / 2)
            .map(|i| s.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).map(|b| b as i8))
            .collect::<Option<Vec<i8>>>()
            .map(Print)
            .ok_or_else(|| serde::de::Error::custom("bad feature print"))
    }
}

/// Face crops are compared at this width (px), only ever downsampled.
pub const SHARP_PX: u32 = 80;
/// A face needs this inter-ocular distance (px) for its eyes to be judged…
const EYES_MIN_PX: f32 = 22.0;
/// …and the high-resolution look is worth it below this.
const LOOK_AGAIN_PX: f32 = 60.0;

pub enum Engine {
    /// ONNX sessions, one set per worker at a time.
    Onnx(std::sync::Mutex<Vec<onnx::Nets>>),
    /// Apple Vision (macOS): built in, nothing to load.
    #[cfg(target_os = "macos")]
    Vision,
}

/// The engine chain: `force` (SIFTSHOT_FACES) picks one step, else Vision, then ONNX.
fn chain<E>(force: Option<&str>, vision: impl FnOnce() -> Option<E>, onnx: impl FnOnce() -> Option<E>) -> Option<E> {
    match force {
        Some("off") => None,
        Some("onnx") => onnx(),
        Some("vision") => vision(),
        _ => vision().or_else(onnx),
    }
}

/// This module's measuring rules: part of every engine id, so a change re-measures (ADR 0001).
/// f2: head pitch, capture quality, looking down isn't judged. f3: Vision without the second look.
const RULES: &str = "f3";

impl Engine {
    /// The face engine for this machine (None: face checks are off, with [`Engine::why_off`]).
    /// The newest engine that runs wins: Apple Vision (macOS, built into the OS), then the ONNX
    /// models if installed (the `face-models` component, as on Windows), then none.
    /// `SIFTSHOT_FACES=vision|onnx|off` forces one step of that chain (for tests and comparisons).
    pub fn load() -> Option<Engine> {
        Self::load_forced(std::env::var("SIFTSHOT_FACES").ok().as_deref())
    }

    /// [`Engine::load`] with `SIFTSHOT_FACES`'s value given (tests pass it instead of the environment).
    pub fn load_forced(force: Option<&str>) -> Option<Engine> {
        chain(force, Self::load_vision, Self::load_onnx)
    }

    /// Why there are no face checks, in a sentence for the UI (None when an engine loads).
    pub fn why_off() -> Option<String> {
        Self::why_off_forced(std::env::var("SIFTSHOT_FACES").ok().as_deref())
    }

    fn why_off_forced(force: Option<&str>) -> Option<String> {
        if Self::load_forced(force).is_some() {
            return None;
        }
        Some(if force == Some("off") {
            "Face checks are switched off (SIFTSHOT_FACES=off).".into()
        } else if cfg!(target_os = "macos") {
            "Face checks are off: Apple Vision isn't available and the face models aren't installed.".into()
        } else {
            "Face checks are off until the face models and the AI runtime are installed (Settings → Updates & components).".into()
        })
    }

    /// The ONNX engine, if its runtime and models are installed.
    pub fn load_onnx() -> Option<Engine> {
        // Missing models or runtime: face checks are off, culling carries on without them (ADR 0001).
        let nets = onnx::Nets::load().ok()?;
        Some(Engine::Onnx(std::sync::Mutex::new(vec![nets])))
    }

    /// Apple Vision, where it runs (macOS); None elsewhere.
    pub fn load_vision() -> Option<Engine> {
        #[cfg(target_os = "macos")]
        if vision::available() {
            return Some(Engine::Vision);
        }
        None
    }

    /// Identifies the engine and this module's measuring rules, recorded with each result.
    pub fn id(&self) -> String {
        match self {
            Engine::Onnx(_) => format!("onnx:{}:{RULES}", onnx::models_version()),
            #[cfg(target_os = "macos")]
            Engine::Vision => format!("vision:{}:{}:{RULES}", vision::EAR_HALF, vision::MIN_SCORE),
        }
    }

    /// Whole-picture scores (aesthetics, a feature print) where the engine has them; empty
    /// elsewhere, which switches those ranking terms off.
    pub fn scene(&self, img: &RgbImage) -> anyhow::Result<Scene> {
        match self {
            Engine::Onnx(_) => Ok(Scene::default()),
            #[cfg(target_os = "macos")]
            Engine::Vision => vision::scene(img),
        }
    }

    /// Faces in `img`; only those at least `min_h` px tall need eyes and landmarks. An error means
    /// the picture wasn't looked at (not that it has no faces).
    fn detect(&self, img: &RgbImage, min_h: f32) -> anyhow::Result<Vec<RawFace>> {
        match self {
            Engine::Onnx(pool) => {
                // One set of sessions per worker thread at a time; more are made as needed.
                let nets = pool.lock().unwrap_or_else(|p| p.into_inner()).pop();
                let mut nets = match nets {
                    Some(n) => n,
                    None => onnx::Nets::load()?,
                };
                let r = nets.detect(img, min_h);
                pool.lock().unwrap_or_else(|p| p.into_inner()).push(nets);
                r
            }
            #[cfg(target_os = "macos")]
            Engine::Vision => {
                // Vision finds small faces itself (no tiling); `min_h` only saves ONNX work.
                let _ = min_h;
                vision::detect(img)
            }
        }
    }

    /// Whether small main faces are looked at again in a sharper decode (the ONNX engine: its
    /// mesh needs the pixels; Vision doesn't).
    fn looks_again(&self) -> bool {
        match self {
            Engine::Onnx(_) => true,
            #[cfg(target_os = "macos")]
            Engine::Vision => false,
        }
    }

    /// Faces of the photo at `path`, given its analysis image (`img`, ~1/4 of a Sony's full
    /// size). Small main faces are looked at again in a sharper decode. An error (a detector request
    /// that failed even after retrying) means the faces weren't measured: callers store none, so
    /// the photo is measured again later, never recorded as having no faces.
    pub fn analyse(&self, path: &Path, img: &RgbImage) -> anyhow::Result<FaceSet> {
        self.analyse_from(path, img, self.min_score())
    }

    /// Detections below this confidence are ignored. Each detector has its own scale: YuNet
    /// scores a clear face 0.9+, Vision's face rectangles 0.6–0.8 (docs/research/faces.md,
    /// "Detector confidence").
    pub fn min_score(&self) -> f32 {
        match self {
            Engine::Onnx(_) => onnx::MIN_SCORE,
            #[cfg(target_os = "macos")]
            Engine::Vision => vision::MIN_SCORE,
        }
    }

    /// [`Engine::analyse`] keeping detections from `min_score` up: for choosing the cutoff
    /// (`faceeval scores`); the app always uses [`Engine::min_score`].
    pub fn analyse_from(&self, path: &Path, img: &RgbImage, min_score: f32) -> anyhow::Result<FaceSet> {
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        // Faces too small to ever be a main subject aren't looked at closely.
        let mut raw = self.detect(img, iw.min(ih) * MAIN_MIN_SHARE * 0.8)?;
        raw.retain(|f| f.score >= min_score);
        let mut faces: Vec<(RawFace, f32, Option<f32>)> = Vec::new(); // face, scale to img px, sharpness
        let big = main_candidates(&raw, ih.min(iw));
        let mut hi: Option<Option<RgbImage>> = None;
        for (k, f) in raw.into_iter().enumerate() {
            let iod = dist(f.eye_r, f.eye_l);
            // Vision finds and places small faces from this decode already (tiles); a full-size
            // second decode would cost it more than all of its own work (faces.md, speed).
            if big.contains(&k) && iod < LOOK_AGAIN_PX && self.looks_again() {
                // Decode the full-size preview once (only for photos that need it) and look again.
                let hires = hi.get_or_insert_with(|| crate::preview::decode_at_least(path, (iw.max(ih) * 2.0) as u32));
                if let Some(h) = hires.as_ref().filter(|h| h.width() as f32 > iw * 1.5)
                    && let Some((g, s)) = self.look_again(h, &f, h.width() as f32 / iw, min_score)?
                {
                    faces.push((g, 1.0 / s, None));
                    continue;
                }
            }
            let sharp = face_sharpness(img, &f);
            faces.push((f, 1.0, sharp));
        }
        // Sharpness for faces that were re-measured on the high-resolution decode.
        let faces = faces
            .into_iter()
            .map(|(f, back, sharp)| {
                let sharp = sharp.or_else(|| hi.as_ref().and_then(|h| h.as_ref()).and_then(|h| face_sharpness(h, &f)));
                to_face(&f, back, iw, ih, sharp)
            })
            .collect();
        Ok(FaceSet { engine: self.id(), faces })
    }

    /// Detect again in a crop of the sharper image around `f` (in `img` px; `scale` = hires/img).
    /// Returns the face in hires px and the scale.
    fn look_again(&self, hi: &RgbImage, f: &RawFace, scale: f32, min_score: f32) -> anyhow::Result<Option<(RawFace, f32)>> {
        let [x, y, w, h] = f.rect.map(|v| v * scale);
        let side = w.max(h) * 3.0;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let x0 = (cx - side / 2.0).max(0.0) as u32;
        let y0 = (cy - side / 2.0).max(0.0) as u32;
        let x1 = ((cx + side / 2.0) as u32).min(hi.width());
        let y1 = ((cy + side / 2.0) as u32).min(hi.height());
        if x1 <= x0 + 16 || y1 <= y0 + 16 {
            return Ok(None);
        }
        let crop = image::imageops::crop_imm(hi, x0, y0, x1 - x0, y1 - y0).to_image();
        let found = self.detect(&crop, 0.0)?;
        let (lx, ly) = (cx - x0 as f32, cy - y0 as f32);
        let Some(mut best) = found
            .into_iter()
            .filter(|g| g.score >= min_score * 0.8)
            .min_by(|a, b| centre_dist(a, lx, ly).total_cmp(&centre_dist(b, lx, ly)))
            .filter(|g| centre_dist(g, lx, ly) < w.max(h) * 0.6)
        else {
            return Ok(None);
        };
        let (ox, oy) = (x0 as f32, y0 as f32);
        best.rect[0] += ox;
        best.rect[1] += oy;
        for p in [&mut best.eye_r, &mut best.eye_l, &mut best.nose] {
            p[0] += ox;
            p[1] += oy;
        }
        Ok(Some((best, scale)))
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn centre_dist(f: &RawFace, x: f32, y: f32) -> f32 {
    dist([f.rect[0] + f.rect[2] / 2.0, f.rect[1] + f.rect[3] / 2.0], [x, y])
}

/// Faces big enough to possibly be a main subject (indices), before the closer look.
fn main_candidates(raw: &[RawFace], short: f32) -> Vec<usize> {
    let largest = raw.iter().map(|f| f.rect[3]).fold(0.0, f32::max);
    (0..raw.len()).filter(|&k| raw[k].rect[3] >= (largest * MAIN_VS_LARGEST * 0.8).max(short * MAIN_MIN_SHARE * 0.8)).collect()
}

/// Where the nose projects onto the eye line: 0.5 facing the camera.
fn turn(f: &RawFace) -> f32 {
    let ex = f.eye_l[0] - f.eye_r[0];
    let ey = f.eye_l[1] - f.eye_r[1];
    let l2 = (ex * ex + ey * ey).max(1e-6);
    ((f.nose[0] - f.eye_r[0]) * ex + (f.nose[1] - f.eye_r[1]) * ey) / l2
}

/// A head pitched further down than this (degrees) isn't judged for closed eyes: the lids cover
/// the eyes when someone looks down, and both engines read that as a blink.
pub const LOOKING_DOWN: f32 = 20.0;

fn to_face(f: &RawFace, back: f32, iw: f32, ih: f32, sharpness: Option<f32>) -> Face {
    let turn = turn(f);
    let eye_px = dist(f.eye_r, f.eye_l);
    let judge = eye_px >= EYES_MIN_PX && (turn - 0.5).abs() <= MAX_TURN && f.pitch.is_none_or(|p| p < LOOKING_DOWN);
    Face {
        x: f.rect[0] * back / iw,
        y: f.rect[1] * back / ih,
        w: f.rect[2] * back / iw,
        h: f.rect[3] * back / ih,
        score: f.score,
        turn,
        // The more open eye decides: a wink, or one eye hidden by hair, isn't a blink.
        closed: f.closed.filter(|_| judge).map(|c| c[0].min(c[1])),
        ear: f.ear.map(|e| (e[0] + e[1]) / 2.0),
        sharpness,
        eye_px,
        pitch: f.pitch,
        quality: f.quality,
    }
}

/// Laplacian energy of the central face (brows to mouth, between the cheeks), at [`SHARP_PX`].
/// Built from the eye and nose points so both engines measure the same region.
fn face_sharpness(img: &RgbImage, f: &RawFace) -> Option<f32> {
    let iod = dist(f.eye_r, f.eye_l);
    let side = iod * 2.0;
    // Only faces turned towards the camera: in profile the eye points don't frame the face.
    if side < SHARP_PX as f32 || (turn(f) - 0.5).abs() > MAX_TURN {
        return None;
    }
    let mid = [(f.eye_r[0] + f.eye_l[0]) / 2.0, (f.eye_r[1] + f.eye_l[1]) / 2.0];
    // Centre between the eyes and the nose tip: brows, eyes, nose and upper lip.
    let c = [(mid[0] + f.nose[0]) / 2.0, (mid[1] + f.nose[1]) / 2.0];
    let x0 = (c[0] - side / 2.0).max(0.0) as u32;
    let y0 = (c[1] - side / 2.0).max(0.0) as u32;
    let x1 = ((c[0] + side / 2.0) as u32).min(img.width());
    let y1 = ((c[1] + side / 2.0) as u32).min(img.height());
    if x1 < x0 + SHARP_PX / 2 || y1 < y0 + SHARP_PX / 2 {
        return None;
    }
    let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
    let s = SHARP_PX as f32 / side;
    let (w, h) = (((x1 - x0) as f32 * s).round().max(8.0) as u32, ((y1 - y0) as f32 * s).round().max(8.0) as u32);
    let small = crate::preview::resize(&crop, w, h, fast_image_resize::FilterType::Box);
    Some(laplacian_energy(&image::imageops::grayscale(&small)))
}

/// Variance of the 4-neighbour Laplacian.
pub(crate) fn laplacian_energy(g: &GrayImage) -> f32 {
    let (w, h) = g.dimensions();
    if w < 3 || h < 3 {
        return 0.0;
    }
    let px = g.as_raw();
    let (mut sum, mut sq, mut n) = (0f64, 0f64, 0f64);
    for y in 1..h - 1 {
        let row = (y * w) as usize;
        for x in 1..w - 1 {
            let i = row + x as usize;
            let lap = 4.0 * px[i] as f64 - px[i - 1] as f64 - px[i + 1] as f64 - px[i - w as usize] as f64 - px[i + w as usize] as f64;
            sum += lap;
            sq += lap * lap;
            n += 1.0;
        }
    }
    let m = sum / n;
    (sq / n - m * m) as f32
}

// ---------- main subjects ----------

/// A main subject's face is at least this share of the image's short side tall…
pub const MAIN_MIN_SHARE: f32 = 0.025;
/// …and at least this share of the largest face's height (couples, small groups: not the crowd).
pub const MAIN_VS_LARGEST: f32 = 0.6;
/// Faces turned further than this from facing the camera (|turn − 0.5|) aren't judged.
pub const MAX_TURN: f32 = 0.25;

/// Indices of the photo's main subjects: confident faces that are big in the frame and nearly
/// as big as its largest face. A crowd shot (every face small) has none.
pub fn main_faces(faces: &[Face], aspect: f32) -> Vec<usize> {
    // Heights are fractions of the image height; the short side in those units:
    let short = if aspect >= 1.0 { 1.0 } else { aspect };
    let largest = faces.iter().map(|f| f.h).fold(0.0, f32::max);
    if largest < short * MAIN_MIN_SHARE {
        return vec![];
    }
    (0..faces.len()).filter(|&k| faces[k].h >= largest * MAIN_VS_LARGEST && faces[k].h >= short * MAIN_MIN_SHARE).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pitch: Option<f32>, closed: f32) -> RawFace {
        RawFace {
            rect: [100.0, 100.0, 120.0, 150.0],
            score: 0.95,
            eye_r: [130.0, 160.0],
            eye_l: [190.0, 160.0],
            nose: [160.0, 195.0],
            closed: Some([closed, closed]),
            ear: None,
            pitch,
            yaw: None,
            quality: None,
        }
    }

    #[test]
    fn looking_down_is_not_judged_as_blinking() {
        // Facing the camera, lids shut: closed. Same lids, head pitched well down: not judged.
        assert_eq!(to_face(&raw(Some(2.0), 0.9), 1.0, 1000.0, 800.0, None).closed, Some(0.9));
        assert_eq!(to_face(&raw(None, 0.9), 1.0, 1000.0, 800.0, None).closed, Some(0.9));
        let down = to_face(&raw(Some(LOOKING_DOWN + 10.0), 0.9), 1.0, 1000.0, 800.0, None);
        assert_eq!(down.closed, None);
        assert_eq!(down.pitch, Some(LOOKING_DOWN + 10.0));
        // Looking up stays judged.
        assert!(to_face(&raw(Some(-25.0), 0.9), 1.0, 1000.0, 800.0, None).closed.is_some());
    }

    #[test]
    fn prints_round_trip_and_compare() {
        let a: Vec<f32> = (0..768).map(|k| ((k * 37 % 101) as f32 - 50.0) / 50.0).collect();
        let b: Vec<f32> = (0..768).map(|k| ((k * 53 % 97) as f32 - 48.0) / 48.0).collect();
        let (pa, pb) = (Print::from_f32(&a).unwrap(), Print::from_f32(&b).unwrap());
        assert!((pa.similarity(&pa) - 1.0).abs() < 1e-5);
        assert!(pa.similarity(&pb).abs() < 0.2);
        let json = serde_json::to_string(&Scene { aesthetic: Some(0.3), utility: Some(false), print: Some(pa.clone()) }).unwrap();
        let back: Scene = serde_json::from_str(&json).unwrap();
        assert_eq!(back.print, Some(pa));
        assert!(Print::from_f32(&[0.0; 4]).is_none());
    }

    #[test]
    fn engine_chain_can_be_forced() {
        // The chain with stand-in engines: no runtime is loaded (loading ONNX Runtime sets PATH for
        // the whole process), and SIFTSHOT_FACES is passed in, never set.
        let v = || Some("vision");
        let o = || Some("onnx");
        let none = || None::<&str>;
        assert_eq!(chain(Some("off"), v, o), None);
        assert_eq!(chain(Some("onnx"), v, o), Some("onnx"));
        assert_eq!(chain(Some("onnx"), v, none), None, "forcing ONNX never falls back to Vision");
        assert_eq!(chain(Some("vision"), v, o), Some("vision"));
        assert_eq!(chain(Some("vision"), none, o), None);
        assert_eq!(chain(None, v, o), Some("vision"));
        assert_eq!(chain(None, none, o), Some("onnx"));
        assert_eq!(chain(None, none, none), None);
        assert_eq!(chain(Some("anything else"), none, o), Some("onnx"));
        assert!(Engine::why_off_forced(Some("off")).unwrap().contains("switched off"));
    }

    #[test]
    fn faces_cached_before_pitch_still_load() {
        let old = r#"{"x":0.1,"y":0.1,"w":0.2,"h":0.3,"score":0.9,"turn":0.5,"closed":0.1,"ear":0.3,"sharpness":5.0,"eye_px":40.0}"#;
        let f: Face = serde_json::from_str(old).unwrap();
        assert_eq!((f.pitch, f.quality), (None, None));
    }

    /// The share of the fixture portrait's height that the close-up crop keeps (the face then fills it).
    #[cfg(target_os = "macos")]
    const CLOSE_UP: f32 = 0.15;

    /// Vision on a real portrait (public domain, tests/fixtures/faces): one face, eyes open,
    /// facing the camera, sharp; a picture without a face has none. Skips where Vision can't run.
    #[cfg(target_os = "macos")]
    #[test]
    fn vision_finds_an_open_eyed_face_and_no_face_in_noise() {
        let Some(engine) = Engine::load_vision() else {
            eprintln!("Vision unavailable: skipped");
            return;
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces/armstrong.jpg");
        let img = image::open(&path).unwrap().to_rgb8();
        let set = engine.analyse(&path, &img).unwrap();
        assert!(set.engine.starts_with("vision:"));
        let main = main_faces(&set.faces, img.width() as f32 / img.height() as f32);
        assert_eq!(main.len(), 1, "{set:?}");
        let f = &set.faces[main[0]];
        // The face is in the upper middle of the portrait (x 0.5–0.75, y 0.15–0.45).
        assert!(f.x > 0.45 && f.x + f.w < 0.8 && f.y > 0.1 && f.y + f.h < 0.5, "{f:?}");
        assert!((f.turn - 0.5).abs() < MAX_TURN, "{f:?}");
        assert!(f.closed.is_some_and(|c| c < 0.5), "eyes open: {f:?}");
        assert!(f.pitch.is_some_and(|p| p.abs() < LOOKING_DOWN), "{f:?}");
        assert!(f.quality.is_some_and(|q| q > 0.0), "{f:?}");
        // Noise and a smooth gradient: no faces.
        let noise = crate::testkit::picture(7, 640, 480);
        assert!(engine.analyse(&path, &noise).unwrap().faces.is_empty());
        let scene = engine.scene(&img).unwrap();
        assert!(scene.print.as_ref().is_some_and(|p| p.0.len() >= 128), "{scene:?}");
        let other = engine.scene(&noise).unwrap();
        let (a, b) = (scene.print.unwrap(), other.print.unwrap());
        assert!(a.similarity(&b) < a.similarity(&a) - 0.1);
    }

    /// Each detector has its own confidence scale, so its own cutoff (docs/research/faces.md,
    /// "Detector confidence"): YuNet's stays 0.7; Vision scores close-ups filling the frame in the
    /// 0.6s, which the shared 0.7 used to drop (29% of GFIQA-20k's faces).
    #[test]
    fn each_engine_has_its_own_confidence_cutoff() {
        assert_eq!(onnx::MIN_SCORE, 0.7);
        #[cfg(target_os = "macos")]
        assert_eq!(vision::MIN_SCORE, 0.6);
    }

    /// A close-up that fills the frame (the fixture portrait cropped to the face): Vision is less
    /// sure of it than of the whole portrait, but it's a face and must be found and judged.
    #[cfg(target_os = "macos")]
    #[test]
    fn vision_keeps_a_close_up_it_scores_in_the_sixties() {
        let Some(engine) = Engine::load_vision() else {
            eprintln!("Vision unavailable: skipped");
            return;
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces/armstrong.jpg");
        let img = image::open(&path).unwrap().to_rgb8();
        let (w, h) = (img.width() as f32, img.height() as f32);
        let side = CLOSE_UP * h;
        let (x, y) = (0.625 * w - side / 2.0, 0.30 * h - side / 2.0);
        let crop = image::imageops::crop_imm(&img, x as u32, y as u32, side as u32, side as u32).to_image();
        let close = image::imageops::resize(&crop, 512, 512, image::imageops::FilterType::Lanczos3);
        let all = engine.analyse_from(&path, &close, 0.0).unwrap();
        let f = all.faces.iter().max_by(|a, b| a.h.total_cmp(&b.h)).expect("Vision finds the close-up");
        // Under the old shared cutoff (0.7), so this face used to be dropped.
        assert!((0.6..0.7).contains(&f.score), "a close-up Vision scores in the 0.6s: {f:?}");
        eprintln!("close-up confidence {:.3}", f.score);
        let set = engine.analyse(&path, &close).unwrap();
        assert_eq!(main_faces(&set.faces, 1.0).len(), 1, "{set:?}");
        assert!(set.faces[0].closed.is_some_and(|c| c < 0.5) && set.faces[0].sharpness.is_some(), "{set:?}");
    }
}
