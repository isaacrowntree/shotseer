//! The ONNX face engine (Windows, Linux): YuNet finds faces and five points, MediaPipe's Face
//! Mesh V2 places 478 landmarks on each, and MediaPipe's blendshape model turns those into
//! eye-blink scores. All three are small and run on the CPU (faster than a GPU round trip at
//! these sizes).

use super::RawFace;
use anyhow::{Context, Result, anyhow, bail};
use image::RgbImage;
use ort::session::Session;
use std::path::PathBuf;

use super::{BLEND_FILE as BLEND, MESH_FILE as MESH, YUNET_FILE as YUNET};

/// YuNet's fixed input (the published model is 640×640).
const DET: usize = 640;
/// YuNet detections below this confidence are ignored (a clear face scores 0.9+).
pub const MIN_SCORE: f32 = 0.7;
const MESH_PX: usize = 256;

pub struct Nets {
    det: Session,
    mesh: Session,
    blend: Session,
}

/// Where the models are: the `face-models` component, else `SHOTSEER_MODELS` / the models folder.
fn model(name: &str) -> PathBuf {
    let c = crate::components::dir(crate::components::FACES).join(name);
    if c.is_file() { c } else { crate::ml::models_dir().join(name) }
}

/// The installed models' version (the component's), for the cache key.
pub fn models_version() -> String {
    crate::components::installed(crate::components::FACES).map(|i| i.version).unwrap_or_else(|| "local".into())
}

fn session(name: &str) -> Result<Session> {
    let env = crate::ml::init_runtime()?;
    let p = model(name);
    if !p.is_file() {
        bail!("{} isn't installed", p.display());
    }
    Session::builder(env)
        .map_err(e)?
        .with_intra_threads(1)
        .map_err(e)?
        .with_inter_threads(1)
        .map_err(e)?
        .commit_from_file(&p)
        .map_err(e)
        .with_context(|| format!("loading {}", p.display()))
}

fn e<T: std::fmt::Display>(x: T) -> anyhow::Error {
    anyhow!("{x}")
}

/// MediaPipe's landmark subset that feeds the blendshape model (face_blendshapes_graph.cc).
const BLEND_SUBSET: [usize; 146] = [
    0, 1, 4, 5, 6, 7, 8, 10, 13, 14, 17, 21, 33, 37, 39, 40, 46, 52, 53, 54, 55, 58, 61, 63, 65, 66, 67, 70, 78, 80, 81, 82, 84, 87, 88,
    91, 93, 95, 103, 105, 107, 109, 127, 132, 133, 136, 144, 145, 146, 148, 149, 150, 152, 153, 154, 155, 157, 158, 159, 160, 161, 162,
    163, 168, 172, 173, 176, 178, 181, 185, 191, 195, 197, 234, 246, 249, 251, 263, 267, 269, 270, 276, 282, 283, 284, 285, 288, 291, 293,
    295, 296, 297, 300, 308, 310, 311, 312, 314, 317, 318, 321, 323, 324, 332, 334, 336, 338, 356, 361, 362, 365, 373, 374, 375, 377, 378,
    379, 380, 381, 382, 384, 385, 386, 387, 388, 389, 390, 397, 398, 400, 402, 405, 409, 415, 454, 466, 468, 469, 470, 471, 472, 473, 474,
    475, 476, 477,
];
/// Blendshape outputs: eyeBlinkLeft, eyeBlinkRight (the subject's).
const BLINK_L: usize = 9;
const BLINK_R: usize = 10;

impl Nets {
    pub fn load() -> Result<Nets> {
        Ok(Nets { det: session(YUNET)?, mesh: session(MESH)?, blend: session(BLEND)? })
    }

    /// Every face in `img`; those at least `min_h` px tall with landmarks and eye closure.
    pub fn detect(&mut self, img: &RgbImage, min_h: f32) -> Result<Vec<RawFace>> {
        let mut out = Vec::new();
        for mut f in self.yunet_all(img)? {
            if f.rect[3] < min_h {
                out.push(f); // background faces: where they are is enough
                continue;
            }
            // The mesh model also says whether there's a face at all: YuNet sometimes takes the
            // back of a head or a patterned shirt for one.
            if self.landmarks(img, &mut f)? {
                out.push(f);
            }
        }
        Ok(out)
    }

    /// YuNet on the whole picture (big faces) and on 640 px tiles of it at 960 px (small ones:
    /// a main subject's face, 2.5% of the short side, is then 16 px or more).
    fn yunet_all(&mut self, img: &RgbImage) -> Result<Vec<RawFace>> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let long = w.max(h);
        let mut all = Vec::new();
        let s = DET as f32 / long;
        let small = crate::preview::resize(
            img,
            (w * s).round().max(1.0) as u32,
            (h * s).round().max(1.0) as u32,
            fast_image_resize::FilterType::Box,
        );
        for f in self.yunet(&small, 0, 0)? {
            all.push(scale_face(f, 1.0 / s));
        }
        if long > DET as f32 * 1.2 {
            let t = (DET as f32 * 1.5).min(long) / long;
            let (tw, th) = ((w * t).round() as u32, (h * t).round() as u32);
            let mid = crate::preview::resize(img, tw, th, fast_image_resize::FilterType::Box);
            for y in positions(th) {
                for x in positions(tw) {
                    let tile = image::imageops::crop_imm(&mid, x, y, (DET as u32).min(tw - x), (DET as u32).min(th - y)).to_image();
                    // Only small faces from tiles: big ones may be cut by the tile edge and the whole-picture pass has them.
                    for f in self.yunet(&tile, x, y)?.into_iter().filter(|f| f.rect[3] < DET as f32 * 0.25) {
                        all.push(scale_face(f, 1.0 / t));
                    }
                }
            }
        }
        Ok(nms(all, 0.3))
    }

    /// One YuNet run on an image of at most 640×640 (zero-padded), offset by (ox, oy).
    fn yunet(&mut self, img: &RgbImage, ox: u32, oy: u32) -> Result<Vec<RawFace>> {
        let plane = DET * DET;
        let mut data = vec![0f32; 3 * plane];
        for (x, y, p) in img.enumerate_pixels() {
            let i = y as usize * DET + x as usize;
            // BGR, 0..255, as OpenCV feeds it.
            data[i] = p[2] as f32;
            data[plane + i] = p[1] as f32;
            data[2 * plane + i] = p[0] as f32;
        }
        let input = ort::value::TensorRef::from_array_view(([1usize, 3, DET, DET], &data[..])).map_err(e)?;
        let out = self.det.run(ort::inputs!["input" => input]).map_err(e)?;
        let mut faces = Vec::new();
        for stride in [8usize, 16, 32] {
            let get = |n: &str| -> Result<&[f32]> { Ok(out[format!("{n}_{stride}").as_str()].try_extract_tensor::<f32>().map_err(e)?.1) };
            let (cls, obj, bbox, kps) = (get("cls")?, get("obj")?, get("bbox")?, get("kps")?);
            let cols = DET / stride;
            for (i, (&c, &o)) in cls.iter().zip(obj).enumerate() {
                let score = (c.clamp(0.0, 1.0) * o.clamp(0.0, 1.0)).sqrt();
                if score < MIN_SCORE * 0.8 {
                    continue;
                }
                let (r, col) = ((i / cols) as f32, (i % cols) as f32);
                let st = stride as f32;
                let b = &bbox[i * 4..i * 4 + 4];
                let (cx, cy) = ((col + b[0]) * st, (r + b[1]) * st);
                let (bw, bh) = (b[2].exp() * st, b[3].exp() * st);
                let k = &kps[i * 10..i * 10 + 10];
                let pt = |n: usize| [(k[2 * n] + col) * st + ox as f32, (k[2 * n + 1] + r) * st + oy as f32];
                faces.push(RawFace {
                    rect: [cx - bw / 2.0 + ox as f32, cy - bh / 2.0 + oy as f32, bw, bh],
                    score,
                    eye_r: pt(0),
                    eye_l: pt(1),
                    nose: pt(2),
                    closed: None,
                    ear: None,
                    pitch: None,
                    yaw: None,
                    quality: None,
                    pts5: Some([pt(0), pt(1), pt(2), pt(3), pt(4)]),
                    landmarks: None,
                    regions: None,
                });
            }
        }
        Ok(faces)
    }

    /// Face Mesh on a rotated crop around the face (twice: from YuNet's eyes, then from the
    /// mesh itself, as MediaPipe tracks), then blendshapes.
    /// False when the mesh model sees no face there.
    fn landmarks(&mut self, img: &RgbImage, f: &mut RawFace) -> Result<bool> {
        // Faces too small for the mesh to see eyelids: keep YuNet's points only.
        if super::dist(f.eye_r, f.eye_l) < 6.0 {
            return Ok(true);
        }
        let dx = f.eye_l[0] - f.eye_r[0];
        let dy = f.eye_l[1] - f.eye_r[1];
        let mut roi = Roi {
            cx: f.rect[0] + f.rect[2] / 2.0,
            cy: f.rect[1] + f.rect[3] / 2.0,
            side: f.rect[2].max(f.rect[3]) * 1.5,
            angle: dy.atan2(dx),
        };
        let mut pts = Vec::new();
        let mut pitch = None;
        for pass in 0..2 {
            let crop = roi.sample(img);
            let input = ort::value::TensorRef::from_array_view(([1usize, MESH_PX, MESH_PX, 3], &crop[..])).map_err(e)?;
            let out = self.mesh.run(ort::inputs![input]).map_err(e)?;
            let (_, lm) = out[0].try_extract_tensor::<f32>().map_err(e)?;
            let (_, pres) = out[1].try_extract_tensor::<f32>().map_err(e)?;
            if lm.len() < 478 * 3 {
                bail!("the face mesh returned {} values", lm.len());
            }
            if 1.0 / (1.0 + (-pres[0]).exp()) < 0.5 {
                return Ok(false); // no face after all (or too blurred to place)
            }
            pts = (0..478).map(|k| roi.project(lm[3 * k] / MESH_PX as f32, lm[3 * k + 1] / MESH_PX as f32)).collect::<Vec<_>>();
            pitch = Some(mesh_pitch(lm));
            if pass == 0 {
                roi = Roi::from_landmarks(&pts);
            }
        }
        let mid = |a: usize, b: usize| [(pts[a][0] + pts[b][0]) / 2.0, (pts[a][1] + pts[b][1]) / 2.0];
        f.eye_r = mid(33, 133);
        f.eye_l = mid(362, 263);
        f.nose = pts[1];
        let d = |a: usize, b: usize| super::dist(pts[a], pts[b]);
        let ear_r = (d(160, 144) + d(158, 153)) / (2.0 * d(33, 133)).max(1e-3);
        let ear_l = (d(385, 380) + d(387, 373)) / (2.0 * d(362, 263)).max(1e-3);
        f.ear = Some([ear_r, ear_l]);
        f.pitch = pitch;
        f.regions = Some(mesh_regions(&pts));
        let sub: Vec<f32> = BLEND_SUBSET.iter().flat_map(|&k| pts[k]).collect();
        let input = ort::value::TensorRef::from_array_view(([1usize, 146, 2], &sub[..])).map_err(e)?;
        let out = self.blend.run(ort::inputs![input]).map_err(e)?;
        let (_, bs) = out[0].try_extract_tensor::<f32>().map_err(e)?;
        if bs.len() >= 52 {
            f.closed = Some([bs[BLINK_R], bs[BLINK_L]]);
        }
        Ok(true)
    }
}

/// MediaPipe Face Mesh's outlines (its `face_mesh_connections` index lists): the face oval, the
/// eyes and brows (image-left first: the subject's right), the outer lips and a ring round the
/// lower nose.
const OVAL: [usize; 36] = [
    10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152, 148, 176, 149, 150, 136, 172, 58, 132,
    93, 234, 127, 162, 21, 54, 103, 67, 109,
];
const EYE_R: [usize; 16] = [33, 246, 161, 160, 159, 158, 157, 173, 133, 155, 154, 153, 145, 144, 163, 7];
const EYE_L: [usize; 16] = [362, 398, 384, 385, 386, 387, 388, 466, 263, 249, 390, 373, 374, 380, 381, 382];
const BROW_R: [usize; 5] = [46, 53, 52, 65, 55];
const BROW_L: [usize; 5] = [285, 295, 282, 283, 276];
const LIPS: [usize; 20] = [61, 185, 40, 39, 37, 0, 267, 269, 270, 409, 291, 375, 321, 405, 314, 17, 84, 181, 91, 146];
const NOSE: [usize; 12] = [48, 64, 98, 97, 2, 326, 327, 294, 278, 275, 4, 45];

/// The mesh's outlines as [`super::Regions`].
fn mesh_regions(p: &[[f32; 2]]) -> super::Regions {
    let pick = |ix: &[usize]| ix.iter().filter_map(|&i| p.get(i).copied()).collect::<Vec<_>>();
    super::Regions {
        contour: pick(&OVAL),
        closed: true,
        eyes: [pick(&EYE_R), pick(&EYE_L)],
        brows: [pick(&BROW_R), pick(&BROW_L)],
        lips: pick(&LIPS),
        nose: pick(&NOSE),
    }
}

/// Forehead (10) and chin (152) in the mesh.
const FOREHEAD: usize = 10;
const CHIN: usize = 152;
/// The mesh's forehead-to-chin line leans this far (degrees) on a face Vision calls level:
/// subtracted so both engines share a zero (median difference on 2,307 CEW faces; slope 0.91).
const MESH_PITCH_ZERO: f32 = 7.5;

/// Head pitch from the mesh's depth (degrees, positive looking down): looking down brings the
/// forehead towards the camera and takes the chin away. The crop is rolled upright, so its y
/// runs down the face; x, y and z share the crop's pixel scale.
fn mesh_pitch(lm: &[f32]) -> f32 {
    let p = |k: usize| [lm[3 * k], lm[3 * k + 1], lm[3 * k + 2]];
    let (top, chin) = (p(FOREHEAD), p(CHIN));
    (chin[2] - top[2]).atan2((chin[1] - top[1]).max(1e-3)).to_degrees() - MESH_PITCH_ZERO
}

/// A rotated square region of the image.
struct Roi {
    cx: f32,
    cy: f32,
    side: f32,
    angle: f32,
}

impl Roi {
    /// MediaPipe's tracking ROI: the landmarks' bounding box in the eye-line frame, 1.5× and square.
    fn from_landmarks(p: &[[f32; 2]]) -> Roi {
        let angle = (p[263][1] - p[33][1]).atan2(p[263][0] - p[33][0]);
        let (c, s) = (angle.cos(), angle.sin());
        let (mut a0, mut a1, mut b0, mut b1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for q in p.iter().take(468) {
            let (u, v) = (q[0] * c + q[1] * s, -q[0] * s + q[1] * c);
            (a0, a1, b0, b1) = (a0.min(u), a1.max(u), b0.min(v), b1.max(v));
        }
        let (u, v) = ((a0 + a1) / 2.0, (b0 + b1) / 2.0);
        Roi { cx: u * c - v * s, cy: u * s + v * c, side: (a1 - a0).max(b1 - b0) * 1.5, angle }
    }

    /// Crop-normalised (0..1) → image px.
    fn project(&self, u: f32, v: f32) -> [f32; 2] {
        let (x, y) = ((u - 0.5) * self.side, (v - 0.5) * self.side);
        let (c, s) = (self.angle.cos(), self.angle.sin());
        [self.cx + x * c - y * s, self.cy + x * s + y * c]
    }

    /// The region as the mesh model's input: 256×256 RGB in 0..1 (NHWC), bilinear, black outside.
    fn sample(&self, img: &RgbImage) -> Vec<f32> {
        let (w, h) = (img.width() as i32, img.height() as i32);
        let raw = img.as_raw();
        let mut out = vec![0f32; MESH_PX * MESH_PX * 3];
        for v in 0..MESH_PX {
            for u in 0..MESH_PX {
                let [x, y] = self.project((u as f32 + 0.5) / MESH_PX as f32, (v as f32 + 0.5) / MESH_PX as f32);
                let (x, y) = (x - 0.5, y - 0.5);
                let (x0, y0) = (x.floor() as i32, y.floor() as i32);
                let (fx, fy) = (x - x0 as f32, y - y0 as f32);
                let o = (v * MESH_PX + u) * 3;
                for (yy, wy) in [(y0, 1.0 - fy), (y0 + 1, fy)] {
                    for (xx, wx) in [(x0, 1.0 - fx), (x0 + 1, fx)] {
                        if xx < 0 || yy < 0 || xx >= w || yy >= h {
                            continue;
                        }
                        let i = (yy * w + xx) as usize * 3;
                        let k = wx * wy / 255.0;
                        out[o] += raw[i] as f32 * k;
                        out[o + 1] += raw[i + 1] as f32 * k;
                        out[o + 2] += raw[i + 2] as f32 * k;
                    }
                }
            }
        }
        out
    }
}

/// Tile origins covering `len` px with 640 px tiles that overlap by at least 25%.
fn positions(len: u32) -> Vec<u32> {
    let t = DET as u32;
    if len <= t {
        return vec![0];
    }
    let n = (len - t).div_ceil(t * 3 / 4) + 1;
    (0..n).map(|k| (len - t) * k / (n - 1)).collect()
}

fn scale_face(mut f: RawFace, s: f32) -> RawFace {
    f.rect = f.rect.map(|v| v * s);
    for p in [&mut f.eye_r, &mut f.eye_l, &mut f.nose] {
        *p = p.map(|v| v * s);
    }
    if let Some(p5) = f.pts5.as_mut() {
        for p in p5 {
            *p = p.map(|v| v * s);
        }
    }
    f
}

fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    let i = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    i / (a[2] * a[3] + b[2] * b[3] - i).max(1e-6)
}

fn nms(mut v: Vec<RawFace>, thr: f32) -> Vec<RawFace> {
    v.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<RawFace> = Vec::new();
    for f in v {
        if keep.iter().all(|k| iou(&k.rect, &f.rect) < thr) {
            keep.push(f);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_with_overlap() {
        assert_eq!(positions(500), vec![0]);
        let p = positions(1280);
        assert_eq!(p.first(), Some(&0));
        assert_eq!(*p.last().unwrap() + 640, 1280);
        assert!(p.windows(2).all(|w| w[1] - w[0] <= 480));
    }

    #[test]
    fn pitch_from_mesh_depth() {
        let mut lm = vec![0f32; 478 * 3];
        // Forehead at the top, chin 100 px below, same depth: level.
        lm[3 * CHIN + 1] = 100.0;
        assert!((mesh_pitch(&lm) + MESH_PITCH_ZERO).abs() < 1e-3);
        // Chin 58 px further from the camera than the forehead: looking down about 30°.
        lm[3 * CHIN + 2] = 57.7;
        assert!((mesh_pitch(&lm) + MESH_PITCH_ZERO - 30.0).abs() < 0.5);
        lm[3 * CHIN + 2] = -57.7;
        assert!(mesh_pitch(&lm) + MESH_PITCH_ZERO < -29.0);
    }

    #[test]
    fn roi_round_trip() {
        let r = Roi { cx: 100.0, cy: 50.0, side: 40.0, angle: 0.3 };
        let p = r.project(0.5, 0.5);
        assert!((p[0] - 100.0).abs() < 1e-4 && (p[1] - 50.0).abs() < 1e-4);
        // The crop's +u axis runs along the angle.
        let q = r.project(1.0, 0.5);
        assert!(((q[1] - 50.0) / (q[0] - 100.0) - 0.3f32.tan()).abs() < 1e-4);
    }
}
