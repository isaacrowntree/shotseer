//! Faces for culling: where the faces are, whether their eyes are open, and whether the face
//! itself is sharp (ADR 0006).
//!
//! The engine is ONNX Runtime with OpenCV Zoo's YuNet detector (MIT) and MediaPipe's Face Mesh
//! V2 + blendshape models (Apache-2.0), downloaded as the `face-models` component (Windows,
//! Linux). macOS is meant to use Apple's Vision framework instead; until that engine exists the
//! face checks are off there (no component is offered), and culling works as before.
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
}

impl Engine {
    /// The face engine for this machine, if its parts are installed (None: face checks are off).
    pub fn load() -> Option<Engine> {
        // Missing models or runtime: face checks are off, culling carries on without them (ADR 0001).
        let nets = onnx::Nets::load().ok()?;
        Some(Engine::Onnx(std::sync::Mutex::new(vec![nets])))
    }

    /// Identifies the engine and this module's measuring rules, recorded with each result.
    pub fn id(&self) -> String {
        match self {
            Engine::Onnx(_) => format!("onnx:{}:f1", onnx::models_version()),
        }
    }

    /// Faces in `img`; only those at least `min_h` px tall need eyes and landmarks.
    fn detect(&self, img: &RgbImage, min_h: f32) -> Vec<RawFace> {
        match self {
            Engine::Onnx(pool) => {
                // One set of sessions per worker thread at a time; more are made as needed.
                let nets = pool.lock().unwrap_or_else(|p| p.into_inner()).pop();
                let Some(mut nets) = nets.or_else(|| onnx::Nets::load().ok()) else { return vec![] };
                let r = nets.detect(img, min_h).unwrap_or_else(|e| {
                    eprintln!("siftshot: face detection failed: {e:#}");
                    vec![]
                });
                pool.lock().unwrap_or_else(|p| p.into_inner()).push(nets);
                r
            }
        }
    }

    /// Faces of the photo at `path`, given its analysis image (`img`, ~1/4 of a Sony's full
    /// size). Small main faces are looked at again in a sharper decode.
    pub fn analyse(&self, path: &Path, img: &RgbImage) -> FaceSet {
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        // Faces too small to ever be a main subject aren't looked at closely.
        let mut raw = self.detect(img, iw.min(ih) * MAIN_MIN_SHARE * 0.8);
        raw.retain(|f| f.score >= MIN_SCORE);
        let mut faces: Vec<(RawFace, f32, Option<f32>)> = Vec::new(); // face, scale to img px, sharpness
        let big = main_candidates(&raw, ih.min(iw));
        let mut hi: Option<Option<RgbImage>> = None;
        for (k, f) in raw.into_iter().enumerate() {
            let iod = dist(f.eye_r, f.eye_l);
            if big.contains(&k) && iod < LOOK_AGAIN_PX {
                // Decode the full-size preview once (only for photos that need it) and look again.
                let hires = hi.get_or_insert_with(|| crate::preview::decode_at_least(path, (iw.max(ih) * 2.0) as u32));
                if let Some(h) = hires.as_ref().filter(|h| h.width() as f32 > iw * 1.5)
                    && let Some((g, s)) = self.look_again(h, &f, h.width() as f32 / iw)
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
        FaceSet { engine: self.id(), faces }
    }

    /// Detect again in a crop of the sharper image around `f` (in `img` px; `scale` = hires/img).
    /// Returns the face in hires px and the scale.
    fn look_again(&self, hi: &RgbImage, f: &RawFace, scale: f32) -> Option<(RawFace, f32)> {
        let [x, y, w, h] = f.rect.map(|v| v * scale);
        let side = w.max(h) * 3.0;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let x0 = (cx - side / 2.0).max(0.0) as u32;
        let y0 = (cy - side / 2.0).max(0.0) as u32;
        let x1 = ((cx + side / 2.0) as u32).min(hi.width());
        let y1 = ((cy + side / 2.0) as u32).min(hi.height());
        if x1 <= x0 + 16 || y1 <= y0 + 16 {
            return None;
        }
        let crop = image::imageops::crop_imm(hi, x0, y0, x1 - x0, y1 - y0).to_image();
        let found = self.detect(&crop, 0.0);
        let (lx, ly) = (cx - x0 as f32, cy - y0 as f32);
        let mut best = found
            .into_iter()
            .filter(|g| g.score >= MIN_SCORE * 0.8)
            .min_by(|a, b| centre_dist(a, lx, ly).total_cmp(&centre_dist(b, lx, ly)))
            .filter(|g| centre_dist(g, lx, ly) < w.max(h) * 0.6)?;
        let (ox, oy) = (x0 as f32, y0 as f32);
        best.rect[0] += ox;
        best.rect[1] += oy;
        for p in [&mut best.eye_r, &mut best.eye_l, &mut best.nose] {
            p[0] += ox;
            p[1] += oy;
        }
        Some((best, scale))
    }
}

/// Detections below this confidence are ignored.
const MIN_SCORE: f32 = 0.7;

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

fn to_face(f: &RawFace, back: f32, iw: f32, ih: f32, sharpness: Option<f32>) -> Face {
    let turn = turn(f);
    let eye_px = dist(f.eye_r, f.eye_l);
    let judge = eye_px >= EYES_MIN_PX && (turn - 0.5).abs() <= MAX_TURN;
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
