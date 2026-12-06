//! Faces for culling: where the faces are, whether their eyes are open, and whether the face
//! itself is sharp (ADR 0006).
//!
//! Two engines report the same things. On Windows and Linux: ONNX Runtime with OpenCV Zoo's
//! YuNet detector (MIT) and MediaPipe's Face Mesh V2 + blendshape models (Apache-2.0), downloaded
//! as the `face-models` component. On macOS: Apple's Vision framework (`vision.rs`), built in, so
//! face checks are on with nothing to install (`SHOTSEER_FACES=onnx` runs the ONNX engine there
//! instead, given the runtime and models in `SHOTSEER_MODELS`, for comparing engines).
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

pub mod heads;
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
    /// How sharp the detail inside the eye boxes is (the sharper eye), and the sharpest box of the same
    /// size anywhere on the head (ears, hair, jaw), both at one scale and whatever their contrast
    /// ([`regions`]): far apart when the focus landed on the ear, not the eye. None when the face is
    /// too small or turned to judge, the eyes have no detail to judge (deep shade), or they're covered.
    #[serde(default)]
    pub eye_sharpness: Option<f32>,
    #[serde(default)]
    pub head_sharpness: Option<f32>,
    /// The eyes are behind sunglasses (dark, flat, colourless lenses where the eyes should be, the
    /// face's skin around them: [`eyewear`]). Then neither closed eyes nor the eyes' focus are judged:
    /// the face's own sharpness stands for them (the frames sit in the eyes' plane).
    #[serde(default)]
    pub eyewear: bool,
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
    /// The five points identity models align on (`people::align::TEMPLATE`), image-left first:
    /// eye, eye, nose tip, mouth corner, mouth corner.
    pub pts5: Option<[[f32; 2]; 5]>,
    /// Every landmark the engine placed (Apple Vision's 76-point constellation), for calibrating.
    pub landmarks: Option<Vec<[f32; 2]>>,
    /// The face's parts as outlines (`develop::skin`'s facial-skin mask), when the engine places them.
    pub regions: Option<Regions>,
}

/// A face's parts as outlines, in the pixels of the image the engine was given: what the face
/// retouch's skin mask (`develop::skin`) is drawn from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Regions {
    /// The face's outline: closed round the forehead (`closed`, the ONNX mesh's face oval), else the
    /// jaw line from ear to ear through the chin (Vision's `faceContour`: the forehead is estimated).
    pub contour: Vec<[f32; 2]>,
    pub closed: bool,
    /// Each eye's outline (image-left first), each eyebrow's line, the lips' outer outline, and the
    /// lower nose (nostrils and wings).
    pub eyes: [Vec<[f32; 2]>; 2],
    pub brows: [Vec<[f32; 2]>; 2],
    pub lips: Vec<[f32; 2]>,
    pub nose: Vec<[f32; 2]>,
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

/// The engine chain: `force` (SHOTSEER_FACES) picks one step, else Vision, then ONNX.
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
/// f4: eye-region sharpness against the head (`Face::eye_sharpness`, `head_sharpness`). f5: that
/// sharpness by re-blurring (contrast and thin lines don't count), and sunglasses (`Face::eyewear`).
const RULES: &str = "f5";

impl Engine {
    /// The face engine for this machine (None: face checks are off, with [`Engine::why_off`]).
    /// The newest engine that runs wins: Apple Vision (macOS, built into the OS), then the ONNX
    /// models if installed (the `face-models` component, as on Windows), then none.
    /// `SHOTSEER_FACES=vision|onnx|off` forces one step of that chain (for tests and comparisons).
    pub fn load() -> Option<Engine> {
        Self::load_forced(std::env::var("SHOTSEER_FACES").ok().as_deref())
    }

    /// [`Engine::load`] with `SHOTSEER_FACES`'s value given (tests pass it instead of the environment).
    pub fn load_forced(force: Option<&str>) -> Option<Engine> {
        chain(force, Self::load_vision, Self::load_onnx)
    }

    /// Why there are no face checks, in a sentence for the UI (None when an engine loads).
    pub fn why_off() -> Option<String> {
        Self::why_off_forced(std::env::var("SHOTSEER_FACES").ok().as_deref())
    }

    fn why_off_forced(force: Option<&str>) -> Option<String> {
        if Self::load_forced(force).is_some() {
            return None;
        }
        Some(if force == Some("off") {
            "Face checks are switched off (SHOTSEER_FACES=off).".into()
        } else if cfg!(target_os = "macos") {
            // stream ONBOARD (J12-08): the Mac never downloads face models, so never ask for them.
            "Face checks are off: Apple Vision didn't start on this Mac (it needs macOS 14 or later). Culling works without them.".into()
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
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] // only Vision reads the picture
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

    /// Face rectangles only (px of `img`, with the detector's confidence, no cut): for face
    /// keep-outs (`heads::look`), which gates them itself.
    pub fn face_rects(&self, img: &RgbImage) -> anyhow::Result<Vec<heads::Cue>> {
        match self {
            #[cfg(target_os = "macos")]
            Engine::Vision => Ok(vision::people(img, false)?.faces),
            _ => Ok(self.detect(img, f32::INFINITY)?.into_iter().map(|f| heads::Cue { rect: f.rect, score: f.score }).collect()),
        }
    }

    /// Faces for recognising people (`people`): each with its five alignment points. The ONNX
    /// engine runs only YuNet (its points are the ones SFace and ArcFace expect); Vision its usual pass.
    pub fn identity_faces(&self, img: &RgbImage) -> anyhow::Result<Vec<RawFace>> {
        let mut v = self.detect(img, f32::INFINITY)?;
        let min = self.min_score();
        v.retain(|f| f.score >= min && f.pts5.is_some());
        Ok(v)
    }

    /// Faces with their parts outlined ([`RawFace::regions`]), for the face retouch's skin mask
    /// (`develop::skin`): every face the engine is sure of, however small (ONNX runs its mesh on all).
    pub fn skin_faces(&self, img: &RgbImage) -> anyhow::Result<Vec<RawFace>> {
        let mut v = self.detect(img, 0.0)?;
        let min = self.min_score();
        v.retain(|f| f.score >= min && f.regions.is_some());
        Ok(v)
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
        let mut faces: Vec<(RawFace, f32, Option<Sharpness>)> = Vec::new(); // face, scale to img px, sharpness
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
            let sharp = Sharpness::of(img, &f);
            faces.push((f, 1.0, Some(sharp)));
        }
        // Sharpness for faces that were re-measured on the high-resolution decode.
        let faces = faces
            .into_iter()
            .map(|(f, back, sharp)| {
                let sharp = sharp.unwrap_or_else(|| hi.as_ref().and_then(|h| h.as_ref()).map(|h| Sharpness::of(h, &f)).unwrap_or_default());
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
        for p in [&mut best.eye_r, &mut best.eye_l, &mut best.nose].into_iter().chain(best.pts5.iter_mut().flatten()) {
            p[0] += ox;
            p[1] += oy;
        }
        Ok(Some((best, scale)))
    }
}

/// Weights turning Apple Vision's 76 landmarks into the five alignment points identity models
/// expect (YuNet's: eye centres, nose tip, mouth corners), one row per point; each row sums to 1,
/// so the mapping follows the face through any move, turn or scale. Fitted by robust ridge least
/// squares on 14,217 LFW faces both engines found (`docs/research/people/fit5.py`; held-out median
/// error 4–6% of the eye distance; docs/research/people.md, "Vision's five points").
#[rustfmt::skip]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const VISION_FIVE: &[[f32; 76]] = &[
    [0.0921373, -0.0590956, 0.17839, 0.0855345, 0.0401048, -0.0341653, -0.0271868, -0.0823523, 0.0658463, 0.0135792, 0.159408, 0.0558242, 0.0517303, -0.0221352, -0.0736288, 0.00208486, -0.0698074, 0.0751392, 0.11672, -0.003378, -0.0772085, 0.0960096, -0.116787, -0.0222707, 0.156331, -0.049478, 0.0911224, -0.0220296, -0.00595026, 0.0879725, 0.020995, -0.0332272, 0.0733298, 0.0428235, -0.107004, -0.0461061, 7.98589e-05, 0.0124363, 0.0308073, 0.0570026, -0.0552184, -0.0125342, -0.0785471, -0.00674373, -0.0793654, 0.0737314, 0.0669228, 0.0507086, 0.0224971, -0.0156793, 0.041372, -0.0290722, -0.0741676, -0.025429, -0.0328476, -0.0135316, 0.342499, 0.0199477, -0.0451998, -0.0332636, -0.0395085, 0.0848472, 0.0741802, -0.105688, -0.116165, -0.0222756, 0.027593, 0.00367684, 0.0160749, 0.0298708, 0.0911026, 0.0289994, -0.104503, -0.0843711, 0.0765164, 0.169972],
    [0.00411984, 0.0184144, 0.0264707, 0.0974344, 0.0990829, 0.0246351, -0.103547, 0.0190683, 0.0222653, 0.0365065, 0.062848, 0.0244079, 0.0789662, -0.0019181, -0.0413512, 0.0859657, -0.0808096, -0.0496484, 0.141034, -0.0263807, -0.121933, -0.0163307, -0.147778, 0.0758854, 0.224783, -0.00614128, -0.089326, 0.0469849, 0.0983145, -0.00154779, -0.00529406, 0.00975652, -0.0627544, -0.0544928, 0.0747405, 0.0553765, 0.0552108, 0.00823426, -0.0801158, -0.089501, -0.0214819, 0.0502714, 0.00533818, 0.0133363, 0.0695564, -0.0129197, 0.129832, 0.068474, 0.0427554, 0.0355528, 0.00151086, -0.0114914, -0.11515, -0.090674, -0.0153846, 0.271374, -0.0902212, 0.0113236, 0.0944074, 0.290646, 0.0416715, -0.141301, -0.147763, 0.0505572, 0.149623, 0.0989313, -0.0126875, -0.0218805, -0.0196916, -0.08285, -0.117445, -0.0524954, 0.150774, 0.156443, -0.0382441, -0.152335],
    [0.365679, 0.11297, 0.033249, -0.0555296, -0.00264039, -0.0010923, -0.0792586, 0.308921, 0.184263, -0.0404721, 0.0419995, -0.00461166, 0.0230768, -0.0329307, 0.0464503, -0.186613, 0.114964, 0.0198475, -0.0474555, 0.0601145, -0.00715451, -0.14503, -0.0171868, 0.0119735, 0.108496, 0.0298919, -0.0560132, -0.0390582, 0.0208734, 0.0281008, -0.00474872, -0.0235442, -0.0424363, -0.0601418, 0.0166156, 0.0822523, -0.0616739, -0.162544, -0.0521782, 0.125048, 0.103147, 0.0519347, -0.0304201, 0.0111245, 0.101341, 0.102593, 0.124324, 0.0555897, 0.0232456, -0.0360839, 0.0610762, -0.0156975, -0.0754581, -0.0263444, 0.104043, -0.0866549, -0.120531, 0.159282, 0.181505, -0.0262253, -0.127759, -0.155808, -0.103652, 0.0892903, 0.168298, 0.0282767, -0.105192, 0.0899821, -0.0164971, 0.047931, 0.133139, 0.0674095, -0.0478654, -0.0644018, -0.0852139, -0.192202],
    [0.0411257, -0.0978523, 0.103845, 0.0700109, -0.0589762, -0.0317737, 0.137623, 0.0594678, -0.11086, 0.15577, 0.15045, 0.0458763, -0.153287, -0.0814591, -0.00680725, 0.0477839, 0.025099, 0.0250671, -0.0293413, -0.0698955, -0.00787945, 0.149648, -0.00406375, -0.0715243, 0.0317363, -0.109349, 0.300144, 0.0653943, -0.0109968, 0.058053, 0.0386903, -0.0127735, 0.142661, 0.123248, 0.00098194, -0.0752726, -0.0276696, -0.0524048, 0.044413, 0.117402, -0.157369, -0.0453935, -0.145793, -0.0465887, -0.0163213, 0.0705293, -0.108968, -0.0532918, -0.0304827, -0.0223212, -0.0370873, -0.0400347, -0.0876912, 0.0293763, 0.0224984, -0.106772, 0.26142, 0.218272, 0.0744874, -0.198182, -0.0164987, 0.155678, 0.175636, -0.0706305, -0.174609, -0.055237, 0.159935, 0.188386, 0.0282549, -0.0903839, -0.0447531, 0.114197, 0.101004, -0.000434961, 0.0187704, 0.00809389],
    [0.00517089, -0.0657973, 0.0616962, 0.100071, 0.0401072, -0.0641702, -0.0201414, 0.0955344, -0.112079, 0.093126, 0.0621936, -0.00881671, -0.0290232, -0.010775, -0.0348952, 0.153579, -0.0145888, -0.0989303, 0.053806, -0.119653, -0.00906134, 0.0651008, 0.00393176, 0.0187862, 0.0391479, -0.0706699, -0.0387223, 0.1202, 0.137775, 0.00381436, 0.0185569, 0.0100968, -0.0581641, 0.0457565, 0.36142, 0.0739343, -0.0176069, -0.0377971, -0.0294919, -0.087111, -0.113033, 0.0288367, -0.0639383, -0.0509742, 0.0900386, -0.0141421, -0.0588866, -0.0449543, -0.0271632, 0.00322643, 0.000887404, 0.0116326, -0.115263, -0.0502823, -0.0359224, 0.183861, -0.14675, 0.090173, 0.326639, 0.0474094, -0.00958918, -0.0406181, 0.0807984, 0.146513, -0.000169438, -0.0938642, -0.0256045, 0.182677, 0.158945, -0.0619132, -0.192187, -0.0503991, 0.25069, 0.228286, -0.0210583, -0.250213],
];

/// The five alignment points from Vision's 76 landmarks ([`VISION_FIVE`]); None for another
/// constellation (Vision changes its landmark set with a new revision).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn calibrated_five(all: &[[f32; 2]]) -> Option<[[f32; 2]; 5]> {
    if VISION_FIVE.len() != 5 || all.len() != 76 {
        return None;
    }
    let mut out = [[0f32; 2]; 5];
    for (o, w) in out.iter_mut().zip(VISION_FIVE) {
        for (p, k) in all.iter().zip(w) {
            o[0] += p[0] * k;
            o[1] += p[1] * k;
        }
    }
    Some(out)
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

fn to_face(f: &RawFace, back: f32, iw: f32, ih: f32, sharp: Sharpness) -> Face {
    let turn = turn(f);
    let eye_px = dist(f.eye_r, f.eye_l);
    // Behind sunglasses the lids can't be seen, whatever the engine guessed for them.
    let judge = eye_px >= EYES_MIN_PX && (turn - 0.5).abs() <= MAX_TURN && f.pitch.is_none_or(|p| p < LOOKING_DOWN) && !sharp.eyewear;
    let eyes = sharp.regions.filter(|_| !sharp.eyewear);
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
        sharpness: sharp.face,
        eye_px,
        pitch: f.pitch,
        quality: f.quality,
        eye_sharpness: eyes.map(|r| r.0),
        head_sharpness: eyes.map(|r| r.1),
        eyewear: sharp.eyewear,
    }
}

/// A face's sharpness measures, from one picture.
#[derive(Debug, Clone, Copy, Default)]
struct Sharpness {
    face: Option<f32>,
    /// Eyes, head ([`regions`]).
    regions: Option<(f32, f32)>,
    /// Sunglasses ([`eyewear`]).
    eyewear: bool,
}

impl Sharpness {
    fn of(img: &RgbImage, f: &RawFace) -> Sharpness {
        Sharpness { face: face_sharpness(img, f), regions: regions(img, f), eyewear: eyewear(img, f) }
    }
}

/// A box's detail must be at least this many times the face's noise (the mean step between
/// neighbouring pixels in its flattest box) for its sharpness to be judged: below that the measure is
/// the sensor's noise, which reads as perfectly sharp (flat skin, a sky, a dark lens)…
const DETAIL_VS_NOISE: f32 = 3.0;
/// …and at least this many grey levels per pixel step whatever the noise.
const DETAIL_MIN: f32 = 2.0;

/// A box with more than this share of its pixels clipped (at most [`CRUSHED`] or at least [`BLOWN`]
/// grey)…
const CLIPPED_SHARE: f32 = 0.5;
const CRUSHED: u8 = 4;
const BLOWN: u8 = 251;
/// …or a mean step under this (grey levels: a blown sky, a smooth backdrop) has no noise to measure,
/// so it's left out of the face's noise floor. Counted, its zero let the noise of the rest (skin and
/// hair at a high ISO) pass for detail, and noise reads sharper than eyes in focus.
const FLAT_DETAIL: f32 = 0.5;

/// The face's grey picture blurred along each axis (a 5-tap mean), for [`reblur`].
struct Blurred {
    g: GrayImage,
    h: Vec<f32>,
    v: Vec<f32>,
}

impl Blurred {
    fn of(g: GrayImage) -> Blurred {
        let (w, hgt) = (g.width() as usize, g.height() as usize);
        let px = |x: usize, y: usize| g.as_raw()[y * w + x] as f32;
        let mut h = vec![0f32; w * hgt];
        let mut v = vec![0f32; w * hgt];
        for y in 0..hgt {
            for x in 0..w {
                let (mut sh, mut sv) = (0f32, 0f32);
                for d in -2i64..=2 {
                    sh += px((x as i64 + d).clamp(0, w as i64 - 1) as usize, y);
                    sv += px(x, (y as i64 + d).clamp(0, hgt as i64 - 1) as usize);
                }
                h[y * w + x] = sh / 5.0;
                v[y * w + x] = sv / 5.0;
            }
        }
        Blurred { g, h, v }
    }

    /// How sharp the box at (`x0`, `y0`), `side` px square, is, and how much detail it has: the share
    /// of its neighbour-to-neighbour steps that blurring it again takes away (Crété-Roffet et al.,
    /// "The blur effect", 2007), and its mean step (grey levels). Blurring again takes most of a sharp
    /// step away and little of a soft one, whatever its contrast, and an edge and a thin line (an
    /// eyelash, a strand of hair, an earring's chain) both lose about as much when they're sharp.
    fn reblur(&self, x0: u32, y0: u32, side: u32) -> (f32, f32) {
        let w = self.g.width() as usize;
        let px = self.g.as_raw();
        let (mut all, mut lost, mut n) = (0f32, 0f32, 0f32);
        for y in y0 as usize + 1..(y0 + side) as usize {
            for x in x0 as usize + 1..(x0 + side) as usize {
                let i = y * w + x;
                for (j, b) in [(i - 1, &self.h), (i - w, &self.v)] {
                    let d = (px[i] as f32 - px[j] as f32).abs();
                    all += d;
                    lost += (d - (b[i] - b[j]).abs()).max(0.0);
                    n += 1.0;
                }
            }
        }
        if all <= 0.0 { (0.0, 0.0) } else { (lost / all, all / n) }
    }

    /// Whether the box at (`x0`, `y0`), `side` px square, is mostly clipped: blown or crushed.
    fn clipped(&self, x0: u32, y0: u32, side: u32) -> bool {
        let w = self.g.width() as usize;
        let px = self.g.as_raw();
        let (mut out, mut n) = (0u32, 0u32);
        for y in y0 as usize..(y0 + side) as usize {
            for &v in &px[y * w + x0 as usize..y * w + (x0 + side) as usize] {
                out += u32::from(v <= CRUSHED || v >= BLOWN);
                n += 1;
            }
        }
        out as f32 > CLIPPED_SHARE * n as f32
    }
}

/// Eye-region sharpness against the head (E-A4: "focus on the ear, not the eye"). The head box (the
/// face's box widened by half to take in the ears) is resampled so the eyes sit [`SHARP_PX`]` / 2` px
/// apart, the same scale as [`face_sharpness`]; then the sharpness ([`Blurred::reblur`]) of a box half
/// the eye distance wide around each eye (the sharper eye counts: focus on the near eye is focus on the
/// eye) is set against the sharpest box of that size anywhere on the head. Not the Laplacian's energy:
/// that grows with contrast squared, so a backlit head's hairline against the sky out-measured eyes in
/// perfect focus a hundredfold, and it favours thin lines over edges (an earring's chain over an
/// eyelid). Only boxes with detail above the face's noise count ([`DETAIL_VS_NOISE`]). Built from the
/// eye points, so both engines measure the same regions. None for faces too small or too far turned
/// to judge, and for eyes without detail enough to judge (deep shade, a flat lens).
fn regions(img: &RgbImage, f: &RawFace) -> Option<(f32, f32)> {
    measure_regions(img, f).map(|(eyes, head, _)| (eyes, head))
}

/// [`regions`] and the face's noise floor: the mean step of its flattest box that has one, boxes
/// mostly clipped or without a step ([`FLAT_DETAIL`]) left out; 0 when none is left.
fn measure_regions(img: &RgbImage, f: &RawFace) -> Option<(f32, f32, f32)> {
    let iod = dist(f.eye_r, f.eye_l);
    if iod * 2.0 < SHARP_PX as f32 || (turn(f) - 0.5).abs() > MAX_TURN {
        return None;
    }
    let [x, y, w, h] = f.rect;
    let (cx, wide) = (x + w / 2.0, w * 1.5);
    let x0 = (cx - wide / 2.0).max(0.0) as u32;
    let y0 = y.max(0.0) as u32;
    let x1 = ((cx + wide / 2.0) as u32).min(img.width());
    let y1 = ((y + h) as u32).min(img.height());
    if x1 <= x0 + 8 || y1 <= y0 + 8 {
        return None;
    }
    let s = (SHARP_PX as f32 / 2.0) / iod;
    let (sw, sh) = (((x1 - x0) as f32 * s).round().max(8.0) as u32, ((y1 - y0) as f32 * s).round().max(8.0) as u32);
    let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
    let side = ((SHARP_PX as f32 / 4.0).round() as u32).max(6); // half the eye distance, in the resampled px
    if sw < side + 1 || sh < side + 1 {
        return None;
    }
    let b = Blurred::of(image::imageops::grayscale(&crate::preview::resize(&crop, sw, sh, fast_image_resize::FilterType::Box)));
    let sharp_at = |bx: i64, by: i64| b.reblur(bx.clamp(0, (sw - side) as i64) as u32, by.clamp(0, (sh - side) as i64) as u32, side);
    // The head in boxes of the same size, overlapping by half.
    let half = (side / 2).max(1) as usize;
    let boxes: Vec<(f32, f32, [u32; 2])> = (0..=sh - side)
        .step_by(half)
        .flat_map(|by| (0..=sw - side).step_by(half).map(move |bx| (bx, by)))
        .map(|(bx, by)| {
            let (sharp, detail) = sharp_at(bx as i64, by as i64);
            (sharp, detail, [bx, by])
        })
        .collect();
    let noise = boxes
        .iter()
        .filter(|&&(_, detail, [bx, by])| detail >= FLAT_DETAIL && !b.clipped(bx, by, side))
        .map(|bx| bx.1)
        .fold(f32::INFINITY, f32::min);
    let noise = if noise.is_finite() { noise } else { 0.0 };
    let enough = (noise * DETAIL_VS_NOISE).max(DETAIL_MIN);
    let at = |p: [f32; 2]| {
        let a = sharp_at(((p[0] - x0 as f32) * s - side as f32 / 2.0) as i64, ((p[1] - y0 as f32) * s - side as f32 / 2.0) as i64);
        (a.1 >= enough).then_some(a)
    };
    let eyes = match (at(f.eye_r), at(f.eye_l)) {
        (Some(a), Some(b)) => {
            if a.0 >= b.0 {
                a
            } else {
                b
            }
        }
        (a, b) => a.or(b)?,
    };
    let head = boxes.iter().filter(|b| b.1 >= enough).fold((eyes.0, eyes.1, [0, 0]), |m, b| if b.0 > m.0 { *b } else { m });
    tracing::debug!(
        "eye focus: eyes {:.3} (detail {:.1}), head {:.3} (detail {:.1} at {:?} of {sw}x{sh}), noise {noise:.1}",
        eyes.0,
        eyes.1,
        head.0,
        head.1,
        head.2
    );
    Some((eyes.0, head.0, noise))
}

/// Mean luma, luma spread (standard deviation) and mean chroma (max − min of R, G, B) of the box
/// centred on `c` with half sizes `hw` × `hh` px; None when it falls off the picture.
fn box_stats(img: &RgbImage, c: [f32; 2], hw: f32, hh: f32) -> Option<[f32; 3]> {
    let (x0, y0) = ((c[0] - hw).round(), (c[1] - hh).round());
    let (x1, y1) = ((c[0] + hw).round(), (c[1] + hh).round());
    if x0 < 0.0 || y0 < 0.0 || x1 > img.width() as f32 || y1 > img.height() as f32 || x1 < x0 + 2.0 || y1 < y0 + 2.0 {
        return None;
    }
    let (mut s, mut sq, mut ch, mut n) = (0f64, 0f64, 0f64, 0f64);
    for y in y0 as u32..y1 as u32 {
        for x in x0 as u32..x1 as u32 {
            let [r, g, b] = img.get_pixel(x, y).0.map(f64::from);
            let l = 0.299 * r + 0.587 * g + 0.114 * b;
            s += l;
            sq += l * l;
            ch += r.max(g).max(b) - r.min(g).min(b);
            n += 1.0;
        }
    }
    let m = s / n;
    Some([m as f32, (sq / n - m * m).max(0.0).sqrt() as f32, (ch / n) as f32])
}

/// A sunglasses lens, each eye box against its own brightness, never the skin's (a cap's brim shades
/// the eyes far below the sunlit cheeks, and shaded eyes are still eyes): at most this flat (luma spread
/// over the box's own mean luma: an open eye's white beside its iris, or a shut lid's lashes and crease,
/// keep their share in shade as in sun)…
const LENS_FLAT: f32 = 0.15;
/// …and at most this tinted (the box's chroma over its luma, as a share of the skin's chroma over its
/// luma). Shade dims skin but keeps that ratio; a lens is grey or brown glass, far greyer than skin.
const LENS_GREY: f32 = 0.5;
/// Eyes closer than this (px) are flat at any focus, so their boxes must be flatter still
/// ([`LENS_FLAT_SMALL`]).
const SMALL_EYES_PX: f32 = 30.0;
const LENS_FLAT_SMALL: f32 = 0.06;
/// Skin less tinted than this (chroma over luma) can't tell glass from skin: a black-and-white picture,
/// a face under coloured stage light gone grey.
const SKIN_TINT_MIN: f32 = 0.1;

/// Whether the eyes are behind sunglasses: both eye boxes (inside where a lens would be) flat for their
/// own brightness and greyer than the skin beside them (the nose and both cheeks; chroma over luma, so
/// shade doesn't count), whatever the light: dark lenses in the sun, lenses glazed by the sky against
/// it. Never against the skin's brightness: eyes shaded by a cap or a hat's brim are darker than the
/// sunlit skin, and taking them for sunglasses hid real blinks and missed focus. Measured in the
/// picture's own pixels from the eye and nose points, so both engines judge the same regions. False
/// when the face is too small to tell, or its skin has no colour to compare.
///
/// A lens tinted like skin (brown glass on a matching skin tone) is missed. A miss costs little: a flat
/// lens has too little detail for the eyes' focus to be judged ([`regions`]); a false find would hide a
/// real blink.
fn eyewear(img: &RgbImage, f: &RawFace) -> bool {
    let iod = dist(f.eye_r, f.eye_l);
    if iod < EYES_MIN_PX || (turn(f) - 0.5).abs() > MAX_TURN {
        return false;
    }
    // Down the face: perpendicular to the eye line, on the nose's side.
    let (ux, uy) = ((f.eye_l[0] - f.eye_r[0]) / iod, (f.eye_l[1] - f.eye_r[1]) / iod);
    let down = if (f.nose[0] - f.eye_r[0]) * -uy + (f.nose[1] - f.eye_r[1]) * ux >= 0.0 { [-uy, ux] } else { [uy, -ux] };
    let below = |p: [f32; 2], k: f32| [p[0] + down[0] * k * iod, p[1] + down[1] * k * iod];
    let patch = |p: [f32; 2]| box_stats(img, p, 0.1 * iod, 0.1 * iod);
    // The skin's tint: chroma over luma of the patches neither near black nor blown, the middle one.
    let mut tints: Vec<f32> = [patch(f.nose), patch(below(f.eye_r, 0.75)), patch(below(f.eye_l, 0.75))]
        .into_iter()
        .flatten()
        .filter(|s| (12.0..=240.0).contains(&s[0]))
        .map(|s| s[2] / s[0])
        .collect();
    tints.sort_by(f32::total_cmp);
    let Some(&skin) = tints.get(tints.len() / 2) else { return false }; // a silhouette or blown out
    if skin < SKIN_TINT_MIN {
        return false;
    }
    let lens = |p: [f32; 2]| box_stats(img, p, 0.2 * iod, 0.1 * iod);
    let (Some(r), Some(l)) = (lens(f.eye_r), lens(f.eye_l)) else { return false };
    // Each eye box against itself: spread over luma; and its tint against the skin's.
    let rel = |e: [f32; 3]| {
        let m = e[0].max(1.0);
        [e[1] / m, e[2] / m / skin]
    };
    let (r, l) = (rel(r), rel(l));
    let flat = if iod >= SMALL_EYES_PX { LENS_FLAT } else { LENS_FLAT_SMALL };
    let covered = |e: [f32; 2]| e[0] <= flat && e[1] <= LENS_GREY;
    let yes = covered(r) && covered(l);
    tracing::debug!(
        "eyewear: at {:.4} {:.4} {:.4} {:.4} iod {iod:.0} skin tint {skin:.2} eyes [{:.2} {:.2}] [{:.2} {:.2}] -> {yes}",
        f.eye_r[0] / img.width() as f32,
        f.eye_r[1] / img.height() as f32,
        f.eye_l[0] / img.width() as f32,
        f.eye_l[1] / img.height() as f32,
        r[0],
        r[1],
        l[0],
        l[1],
    );
    yes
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
            pts5: None,
            landmarks: None,
            regions: None,
        }
    }

    #[test]
    fn looking_down_is_not_judged_as_blinking() {
        // Facing the camera, lids shut: closed. Same lids, head pitched well down: not judged.
        assert_eq!(to_face(&raw(Some(2.0), 0.9), 1.0, 1000.0, 800.0, Sharpness::default()).closed, Some(0.9));
        assert_eq!(to_face(&raw(None, 0.9), 1.0, 1000.0, 800.0, Sharpness::default()).closed, Some(0.9));
        let down = to_face(&raw(Some(LOOKING_DOWN + 10.0), 0.9), 1.0, 1000.0, 800.0, Sharpness::default());
        assert_eq!(down.closed, None);
        assert_eq!(down.pitch, Some(LOOKING_DOWN + 10.0));
        // Looking up stays judged.
        assert!(to_face(&raw(Some(-25.0), 0.9), 1.0, 1000.0, 800.0, Sharpness::default()).closed.is_some());
    }

    /// The face the synthetic heads below are drawn around: box 200 × 250 at (300, 200), eyes 100 px
    /// apart at (350, 290) and (450, 290), the nose at (400, 340).
    fn head_face() -> RawFace {
        RawFace {
            rect: [300.0, 200.0, 200.0, 250.0],
            score: 0.95,
            eye_r: [350.0, 290.0],
            eye_l: [450.0, 290.0],
            nose: [400.0, 340.0],
            closed: Some([0.1, 0.1]),
            ear: None,
            pitch: None,
            yaw: None,
            quality: None,
            pts5: None,
            landmarks: None,
            regions: None,
        }
    }

    /// Warm skin, gently shaded, over [`head_face`]'s box, on a grey backdrop.
    fn skin_head() -> RgbImage {
        let mut img = RgbImage::from_pixel(800, 600, image::Rgb([90, 90, 90]));
        for y in 200..450 {
            for x in 300..500 {
                let v = ((x - 300) / 16) as u8;
                img.put_pixel(x, y, image::Rgb([190 + v, 140 + v, 110 + v]));
            }
        }
        img
    }

    /// Open eyes at [`head_face`]'s eye points: a white 56 × 26 with a dark iris and pupil, under a
    /// dark lid line; `contrast` 1 is a sunlit eye, less a dimmer one.
    fn draw_eyes(img: &mut RgbImage, contrast: f32) {
        let mix = |c: [f32; 3]| {
            let base = [195.0, 145.0, 115.0];
            image::Rgb([0, 1, 2].map(|k| (base[k] + (c[k] - base[k]) * contrast).round() as u8))
        };
        for (ex, ey) in [(350i32, 290i32), (450, 290)] {
            for dy in -16..=13 {
                for dx in -28..=28 {
                    let (x, y) = ((ex + dx) as u32, (ey + dy) as u32);
                    let r2 = dx * dx + dy * dy;
                    let inside = (dx as f32 / 28.0).powi(2) + (dy as f32 / 13.0).powi(2) <= 1.0;
                    if dy < -13 && dx.abs() < 26 {
                        img.put_pixel(x, y, mix([50.0, 35.0, 30.0])); // the lid line
                    } else if inside && r2 <= 25 {
                        img.put_pixel(x, y, mix([10.0, 10.0, 10.0]));
                    } else if inside && r2 <= 121 {
                        img.put_pixel(x, y, mix([70.0, 45.0, 30.0]));
                    } else if inside {
                        img.put_pixel(x, y, mix([235.0, 235.0, 230.0]));
                    }
                }
            }
        }
    }

    /// The region `x0, y0, w, h` of `img` blurred by a Gaussian of `sigma` px (a focus that missed it).
    fn defocus(img: &mut RgbImage, [x0, y0, w, h]: [u32; 4], sigma: f32) {
        let soft = image::imageops::blur(&image::imageops::crop_imm(img, x0, y0, w, h).to_image(), sigma);
        image::imageops::replace(img, &soft, x0 as i64, y0 as i64);
    }

    /// E-A4 on a synthetic head: a finely textured ear in focus beside eyes the focus missed measure
    /// far apart; the same eyes in focus measure as sharp as the head's sharpest part.
    #[test]
    fn focus_on_the_ear_not_the_eye_is_measured() {
        let head = |sharp_eyes: bool| {
            let mut img = skin_head();
            // The ear, just outside the face box on the left: fine detail, in focus.
            for y in 280u32..360 {
                for x in 262u32..298 {
                    let v = if (x / 4 + y / 4).is_multiple_of(2) { 60u8 } else { 210 };
                    img.put_pixel(x, y, image::Rgb([v, v, v]));
                }
            }
            draw_eyes(&mut img, 1.0);
            if !sharp_eyes {
                for ex in [350, 450] {
                    defocus(&mut img, [ex - 45, 250, 90, 80], 8.0);
                }
            }
            img
        };
        let f = head_face();
        let (eyes, ear) = regions(&head(false), &f).expect("a face this big is judged");
        assert!(eyes < 0.45 * ear, "soft eyes beside a sharp ear: eyes {eyes}, sharpest {ear}");
        let (eyes, sharpest) = regions(&head(true), &f).unwrap();
        assert!(eyes >= 0.7 * sharpest, "sharp eyes are about the head's sharpest: eyes {eyes}, sharpest {sharpest}");
        // Recorded on the face; too small or turned away: not judged.
        let face = to_face(&f, 1.0, 800.0, 600.0, Sharpness::of(&head(false), &f));
        assert!(face.eye_sharpness.zip(face.head_sharpness).is_some_and(|(e, h)| e < 0.45 * h), "{face:?}");
        let small = RawFace { eye_r: [380.0, 290.0], eye_l: [410.0, 290.0], ..f.clone() };
        assert_eq!(regions(&head(false), &small), None);
        let turned = RawFace { nose: [460.0, 340.0], ..f };
        assert_eq!(regions(&head(false), &turned), None);
    }

    /// Against the light: dimly lit eyes in focus beside a hairline cut black against a white sky
    /// (the strongest contrast a picture has) are still the eyes in focus. The Laplacian's energy put
    /// that hairline a hundred times above such eyes, and called the eyes missed.
    #[test]
    fn contrast_is_not_sharpness() {
        let mut img = skin_head();
        for y in 200..450 {
            for x in 250..300 {
                img.put_pixel(x, y, image::Rgb([255, 255, 255])); // the sky beside the head
            }
            for x in 300..318 {
                img.put_pixel(x, y, image::Rgb([5, 5, 5])); // the hair
            }
        }
        draw_eyes(&mut img, 0.35);
        let f = head_face();
        let (eyes, head) = regions(&img, &f).expect("judged");
        assert!(eyes >= 0.7 * head, "dim eyes in focus beside a backlit hairline: eyes {eyes}, sharpest {head}");
        // A blurred step measures softer than a sharp one, and contrast doesn't move either.
        let step = |lo: u8, hi: u8, sigma: f32| {
            let mut g = GrayImage::from_fn(40, 40, |x, _| image::Luma([if x < 20 { lo } else { hi }]));
            if sigma > 0.0 {
                g = image::imageops::blur(&g, sigma);
            }
            Blurred::of(g).reblur(10, 10, 20).0
        };
        let (sharp, faint, soft) = (step(20, 230, 0.0), step(100, 130, 0.0), step(20, 230, 2.5));
        assert!((sharp - faint).abs() < 0.05, "a step's sharpness is its contrast's: {sharp} vs {faint}");
        assert!(soft < 0.6 * sharp, "a blurred step is softer: {soft} vs {sharp}");
    }

    /// Sunglasses: dark, flat, colourless lenses where the eyes are, the skin around them. Found, and
    /// then neither a blink (whatever the engine read off the lenses) nor the eyes' focus is judged.
    /// Lenses glazed by the sky against the light are found too; open eyes, sunlit or dim, never are.
    #[test]
    fn sunglasses_hide_the_eyes() {
        let f = RawFace { closed: Some([0.9, 0.8]), ..head_face() };
        let shades = |lens: [u8; 3]| {
            let mut img = skin_head();
            for (ex, ey) in [(350i32, 290i32), (450, 290)] {
                for dy in -20i32..=20 {
                    for dx in -36i32..=36 {
                        let e = (dx as f32 / 34.0).powi(2) + (dy as f32 / 19.0).powi(2);
                        if e <= 1.25 {
                            let c = if e <= 1.0 { lens } else { [30, 25, 20] }; // the frame round it
                            img.put_pixel((ex + dx) as u32, (ey + dy) as u32, image::Rgb(c));
                        }
                    }
                }
            }
            for x in 384..416 {
                for y in 284..292 {
                    img.put_pixel(x, y, image::Rgb([30, 25, 20])); // the bridge
                }
            }
            img
        };
        for (what, lens) in [("dark lenses", [35, 32, 30]), ("lenses glazed by the sky", [130, 126, 122])] {
            let img = shades(lens);
            assert!(eyewear(&img, &f), "{what}");
            let face = to_face(&f, 1.0, 800.0, 600.0, Sharpness::of(&img, &f));
            assert!(face.eyewear && face.closed.is_none(), "{what}: no blink read off the lenses: {face:?}");
            assert_eq!((face.eye_sharpness, face.head_sharpness), (None, None), "{what}: the eyes' focus isn't judged");
        }
        for contrast in [1.0, 0.5] {
            let mut img = skin_head();
            draw_eyes(&mut img, contrast);
            assert!(!eyewear(&img, &f), "open eyes at contrast {contrast} aren't sunglasses");
            let face = to_face(&f, 1.0, 800.0, 600.0, Sharpness::of(&img, &f));
            assert!(!face.eyewear && face.closed == Some(0.8), "{face:?}");
        }
        // Too small to tell: not sunglasses.
        let small = RawFace { eye_r: [390.0, 290.0], eye_l: [410.0, 290.0], ..f.clone() };
        assert!(!eyewear(&shades([35, 32, 30]), &small));
    }

    /// A cap's brim shades the eyes far below the sunlit nose and cheeks: still skin (its hue, only
    /// darker), so open eyes, shut eyes and bare skin in that shade are never sunglasses, and a blink
    /// there is still read.
    #[test]
    fn eyes_shaded_by_a_cap_are_not_sunglasses() {
        let f = RawFace { closed: Some([0.9, 0.8]), ..head_face() };
        let brim = |img: &mut RgbImage| {
            for y in 230..320 {
                for x in 300..500 {
                    let p = img.get_pixel_mut(x, y);
                    p.0 = p.0.map(|v| (v as f32 * 0.3).round() as u8);
                }
            }
        };
        let shut = |img: &mut RgbImage| {
            for (ex, ey) in [(350i32, 290i32), (450, 290)] {
                for dx in -26i32..=26 {
                    let y = ey + 2 + (dx * dx) / 160; // the lid's lashes, curving down at the corners
                    for dy in 0..3 {
                        img.put_pixel((ex + dx) as u32, (y + dy) as u32, image::Rgb([45, 30, 25]));
                    }
                }
            }
        };
        let open = |img: &mut RgbImage| draw_eyes(img, 1.0);
        type Paint<'a> = &'a dyn Fn(&mut RgbImage);
        let cases: [(&str, Paint); 3] = [("open eyes", &open), ("shut eyes", &shut), ("bare skin", &|_| {})];
        for (what, draw) in cases {
            let mut img = skin_head();
            draw(&mut img);
            brim(&mut img);
            assert!(!eyewear(&img, &f), "{what} in a cap's shade aren't sunglasses");
            let face = to_face(&f, 1.0, 800.0, 600.0, Sharpness::of(&img, &f));
            assert!(!face.eyewear && face.closed == Some(0.8), "{what}: the blink is still read: {face:?}");
        }
        // Black and white: no skin colour to tell glass from skin, so never sunglasses.
        let mut img = skin_head();
        open(&mut img);
        brim(&mut img);
        let grey = image::DynamicImage::ImageLuma8(image::imageops::grayscale(&img)).to_rgb8();
        assert!(!eyewear(&grey, &f));
    }

    /// Against the light at a high ISO: a blown sky beside the head has no noise, and counting it set
    /// the face's noise floor to 0, so the noise on the skin passed for detail, measured sharper than
    /// eyes in focus, and called the focus missed. Clipped and blank boxes are left out of the floor.
    #[test]
    fn a_blown_sky_is_not_the_noise_floor() {
        let mut img = skin_head();
        for y in 0..600 {
            for x in 0..800 {
                if !(300..500).contains(&x) || !(200..450).contains(&y) {
                    img.put_pixel(x, y, image::Rgb([255, 255, 255])); // the sky all round the head
                }
            }
        }
        draw_eyes(&mut img, 1.0);
        // The sensor's noise on the face: ±12 grey, the same pattern every run.
        let mut seed = 0x2545_f491_u32;
        for y in 200..450 {
            for x in 300..500 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let n = (seed % 25) as i32 - 12;
                let p = img.get_pixel_mut(x, y);
                p.0 = p.0.map(|v| (v as i32 + n).clamp(0, 255) as u8);
            }
        }
        let f = head_face();
        let (eyes, head, noise) = measure_regions(&img, &f).expect("judged");
        assert!(noise >= 1.0, "the floor is the skin's noise, not the sky's nothing: {noise}");
        // With the sky's zero for a floor the skin's noise measured sharpest (0.83 against eyes at 0.67).
        assert!(eyes >= 0.9 * head, "eyes in focus in a noisy backlit face: eyes {eyes}, sharpest {head}, noise {noise}");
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
        // the whole process), and SHOTSEER_FACES is passed in, never set.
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
        // J12-08: on a Mac the advice never asks for models the Mac doesn't use.
        if cfg!(target_os = "macos")
            && let Some(w) = Engine::why_off_forced(Some("onnx"))
        {
            assert!(!w.contains("installed"), "{w}");
        }
    }

    #[test]
    fn vision_landmarks_map_to_five_points_that_follow_the_face() {
        assert_eq!(VISION_FIVE.len(), 5);
        for w in VISION_FIVE {
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-3, "each row sums to 1");
        }
        // Any constellation moved, scaled and turned gives its five points moved the same way.
        let base: Vec<[f32; 2]> = (0..76).map(|k| [((k * 37) % 50) as f32, ((k * 11) % 60) as f32]).collect();
        let a = calibrated_five(&base).unwrap();
        let (c, s) = (0.3f32.cos(), 0.3f32.sin());
        let t = |p: [f32; 2]| [2.0 * (p[0] * c - p[1] * s) + 100.0, 2.0 * (p[0] * s + p[1] * c) - 40.0];
        let b = calibrated_five(&base.iter().map(|&p| t(p)).collect::<Vec<_>>()).unwrap();
        for (p, q) in a.iter().zip(b) {
            let want = t(*p);
            assert!((want[0] - q[0]).abs() < 0.05 && (want[1] - q[1]).abs() < 0.05, "{want:?} vs {q:?}");
        }
        assert!(calibrated_five(&base[..60]).is_none(), "another constellation isn't guessed at");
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
