//! The Apple Vision face engine (macOS): nothing to download, runs on the Neural Engine / GPU.
//!
//! `VNDetectFaceLandmarksRequest` gives each face's box, 76 landmarks (eye contours, pupils, nose)
//! and its roll / yaw / pitch; `VNDetectFaceCaptureQualityRequest` on the same faces gives Apple's
//! face capture quality (0..1: lit, sharp, centred). Vision has no blink output, so eye closure is
//! the eye contour's aspect ratio mapped onto the blendshape model's 0..1 scale ([`closure`]);
//! face sharpness is measured by [`super::face_sharpness`] over the same eye + nose region as the
//! ONNX engine, so the two engines' numbers mean the same thing.
//!
//! Whole-picture scores ([`super::Scene`]) come from `VNCalculateImageAestheticsScoresRequest`
//! (macOS 15+) and `VNGenerateImageFeaturePrintRequest`.

use super::{Print, RawFace, Scene};
use image::RgbImage;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFData, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage};
use objc2_foundation::{NSArray, NSDictionary};
use objc2_vision::*;

/// Eye aspect ratio (contour height / width) as Vision's contour draws it, mapped onto the
/// blendshape model's 0..1 closure: 0 at `EAR_OPEN` (the open-eye median on Closed Eyes in the
/// Wild, 0.281), 0.5 (the "eyes closed" threshold) at `EAR_HALF`, 1 at `EAR_SHUT` (below the
/// shut-eye median, 0.090), linear between. `EAR_HALF` is where open eyes are flagged as rarely
/// as the ONNX engine flags them on CEW (1.4% vs 0.6%; recall 75% vs 74%): see
/// docs/research/faces.md, "Vision vs ONNX on CEW".
pub(crate) const EAR_OPEN: f32 = 0.28;
pub(crate) const EAR_HALF: f32 = 0.12;
pub(crate) const EAR_SHUT: f32 = 0.05;

/// Eye closure on the blendshape scale from an eye aspect ratio.
pub(crate) fn closure(ear: f32) -> f32 {
    if ear >= EAR_HALF {
        (0.5 * (EAR_OPEN - ear) / (EAR_OPEN - EAR_HALF)).clamp(0.0, 0.5)
    } else {
        (0.5 + 0.5 * (EAR_HALF - ear) / (EAR_HALF - EAR_SHUT)).clamp(0.5, 1.0)
    }
}

/// Aspect ratio of an eye contour: its extent across the line through its two farthest points
/// (the corners), over the distance between them.
pub(crate) fn contour_ear(pts: &[[f32; 2]]) -> Option<f32> {
    if pts.len() < 4 {
        return None;
    }
    let (mut a, mut b, mut w) = (0, 0, 0f32);
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            let d = super::dist(pts[i], pts[j]);
            if d > w {
                (a, b, w) = (i, j, d);
            }
        }
    }
    if w < 1e-3 {
        return None;
    }
    let (ux, uy) = ((pts[b][0] - pts[a][0]) / w, (pts[b][1] - pts[a][1]) / w);
    let across = |p: &[f32; 2]| -(p[0] - pts[a][0]) * uy + (p[1] - pts[a][1]) * ux;
    let (lo, hi) = pts.iter().map(across).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
    Some((hi - lo) / w)
}

fn centroid(pts: &[[f32; 2]]) -> [f32; 2] {
    let n = pts.len().max(1) as f32;
    [pts.iter().map(|p| p[0]).sum::<f32>() / n, pts.iter().map(|p| p[1]).sum::<f32>() / n]
}

/// The picture as a CGImage (8-bit RGB, device RGB; Vision's models don't care about the profile).
fn cg_image(img: &RgbImage) -> Option<objc2_core_foundation::CFRetained<CGImage>> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let data = CFData::from_bytes(img.as_raw());
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let space = CGColorSpace::new_device_rgb()?;
    // SAFETY: the provider holds w*h*3 bytes, rows of w*3; no decode array.
    unsafe {
        CGImage::new(
            w,
            h,
            8,
            24,
            w * 3,
            Some(&space),
            CGBitmapInfo(0), // kCGImageAlphaNone, default byte order
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

fn handler(cg: &CGImage) -> Retained<VNImageRequestHandler> {
    let opts = NSDictionary::new();
    // SAFETY: an empty options dictionary.
    unsafe { VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), cg, &opts) }
}

/// Whether Vision runs here (it can be missing in a stripped-down VM or sandbox).
pub fn available() -> bool {
    let img = RgbImage::from_pixel(64, 64, image::Rgb([128, 128, 128]));
    autoreleasepool(|_| {
        let Some(cg) = cg_image(&img) else { return false };
        let req = unsafe { VNDetectFaceRectanglesRequest::new() };
        let reqs: Retained<NSArray<VNRequest>> = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(req))]);
        handler(&cg).performRequests_error(&reqs).is_ok()
    })
}

/// Vision misses faces under about a tenth of the picture's short side (measured with
/// `faceeval sizes`: 0% found at 7%, 30–38% at 10%, all at 20%), so smaller ones are looked for in
/// overlapping tiles of this share of each side, where they're 2.5× bigger. A main subject's face
/// can be 2.5% of the short side (`MAIN_MIN_SHARE`).
const TILE: f32 = 0.4;

/// How many Vision calls run at once. Vision queues work on the Neural Engine / GPU; more callers
/// than that only contend. `SIFTSHOT_VISION_THREADS` overrides (0: no cap), default
/// [`default_slots`].
fn slots() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("SIFTSHOT_VISION_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or_else(default_slots))
}

/// The performance cores (Apple Silicon), else every core.
fn default_slots() -> usize {
    let mut n: i32 = 0;
    let mut len = std::mem::size_of::<i32>();
    // SAFETY: a read-only sysctl into an i32.
    let ok = unsafe {
        libc::sysctlbyname(c"hw.perflevel0.physicalcpu".as_ptr(), (&mut n as *mut i32).cast(), &mut len, std::ptr::null_mut(), 0) == 0
    };
    if ok && n > 0 { n as usize } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) }
}

/// A turn at Vision (see [`slots`]); released when dropped.
struct VisionSlot;

static BUSY: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static FREED: std::sync::Condvar = std::sync::Condvar::new();

impl VisionSlot {
    fn take() -> VisionSlot {
        let cap = slots();
        if cap > 0 {
            let mut busy = BUSY.lock().unwrap_or_else(|p| p.into_inner());
            while *busy >= cap {
                busy = FREED.wait(busy).unwrap_or_else(|p| p.into_inner());
            }
            *busy += 1;
        }
        VisionSlot
    }
}

impl Drop for VisionSlot {
    fn drop(&mut self) {
        if slots() > 0 {
            *BUSY.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
            FREED.notify_one();
        }
    }
}

/// A face Vision found: box in image px (top-left origin), confidence, roll / yaw / pitch (radians).
struct Found {
    rect: [f32; 4],
    score: f32,
    pose: [Option<f64>; 3],
    revision: usize,
}

/// Face rectangles (with pose) in `roi` (x, y, w, h in px, top-left origin) of the picture behind
/// `handler`, which is `w`×`h` px. Vision looks at the region at its own resolution (so small
/// faces there are found) without a copy of the pixels.
fn rects_in(handler: &VNImageRequestHandler, (w, h): (f32, f32), rois: &[[f32; 4]]) -> anyhow::Result<Vec<Vec<Found>>> {
    let reqs: Vec<Retained<VNDetectFaceRectanglesRequest>> = rois
        .iter()
        .map(|roi| {
            let rects = unsafe { VNDetectFaceRectanglesRequest::new() };
            if *roi != [0.0, 0.0, w, h] {
                // Normalised, bottom-left origin, and strictly inside [0, 1] (rounding can overshoot).
                let (x, y) = ((roi[0] / w) as f64, (1.0 - (roi[1] + roi[3]) / h).max(0.0) as f64);
                let r =
                    CGRect::new(CGPoint::new(x, y), CGSize::new(((roi[2] / w) as f64).min(1.0 - x), ((roi[3] / h) as f64).min(1.0 - y)));
                unsafe { rects.setRegionOfInterest(r) };
            }
            rects
        })
        .collect();
    // All regions in one perform: Vision prepares the picture once for them.
    let all: Vec<Retained<VNRequest>> = reqs.iter().map(|r| Retained::into_super(Retained::into_super(r.clone()))).collect();
    handler
        .performRequests_error(&NSArray::from_retained_slice(&all))
        .map_err(|e| anyhow::anyhow!("Vision: {}", e.localizedDescription()))?;
    // Boxes are normalised to the whole picture even with a region set (checked with
    // `faceeval sizes`), origin bottom left.
    Ok(reqs
        .iter()
        .map(|rects| {
            let revision = unsafe { rects.revision() };
            unsafe { rects.results() }
                .map(|r| r.to_vec())
                .unwrap_or_default()
                .iter()
                .map(|f| {
                    let b = unsafe { f.boundingBox() };
                    let num = |n: Option<Retained<objc2_foundation::NSNumber>>| n.map(|n| n.doubleValue());
                    Found {
                        rect: [
                            b.origin.x as f32 * w,
                            h - (b.origin.y + b.size.height) as f32 * h,
                            b.size.width as f32 * w,
                            b.size.height as f32 * h,
                        ],
                        score: unsafe { f.confidence() },
                        pose: [num(unsafe { f.roll() }), num(unsafe { f.yaw() }), num(unsafe { f.pitch() })],
                        revision,
                    }
                })
                .collect()
        })
        .collect())
}

/// Every face in `img` with landmarks, pose and capture quality. Faces are found in the whole
/// picture and in a 3×3 grid of overlapping tiles (for faces too small for one pass); landmarks
/// and quality are then measured on the whole picture in one go. One CGImage and one request
/// handler serve every request for the picture.
pub fn detect(img: &RgbImage) -> anyhow::Result<Vec<RawFace>> {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let cg = cg_image(img).ok_or_else(|| anyhow::anyhow!("couldn't make a CGImage"))?;
        let handler = handler(&cg);
        let (w, h) = (img.width() as f32, img.height() as f32);
        let mut all = rects_in(&handler, (w, h), &[[0.0, 0.0, w, h]])?.remove(0);
        // Tiles only find faces under ~10% of the short side. When the whole pass already has a face
        // so big that those couldn't be main subjects next to it (under 60% of its height), skip them.
        let largest = all.iter().map(|f| f.rect[3]).fold(0.0, f32::max);
        let short = w.min(h);
        let small_could_matter = largest * super::MAIN_VS_LARGEST * 0.8 < short * 0.10;
        if w.max(h) >= 600.0 && small_could_matter {
            let (tw, th) = ((w * TILE).floor(), (h * TILE).floor());
            let tiles: Vec<[f32; 4]> =
                (0..9).map(|k| [((w - tw) * (k % 3) as f32 / 2.0).floor(), ((h - th) * (k / 3) as f32 / 2.0).floor(), tw, th]).collect();
            // Only small faces from tiles: big ones may be cut by the tile's edge, and the whole pass has them.
            // Tiles Vision refuses only lose their small faces.
            for tile in rects_in(&handler, (w, h), &tiles).unwrap_or_default() {
                all.extend(tile.into_iter().filter(|f| f.rect[3] < short * 0.15));
            }
        }
        let found = nms(all);
        if found.is_empty() {
            return Ok(vec![]);
        }
        let obs: Vec<Retained<VNFaceObservation>> = found
            .iter()
            .map(|f| {
                let r = f.rect;
                let bb = CGRect::new(
                    CGPoint::new((r[0] / w) as f64, (1.0 - (r[1] + r[3]) / h) as f64),
                    CGSize::new((r[2] / w) as f64, (r[3] / h) as f64),
                );
                let n = |v: Option<f64>| v.map(objc2_foundation::NSNumber::new_f64);
                let [roll, yaw, pitch] = f.pose.map(n);
                unsafe {
                    VNFaceObservation::faceObservationWithRequestRevision_boundingBox_roll_yaw_pitch(
                        f.revision,
                        bb,
                        roll.as_deref(),
                        yaw.as_deref(),
                        pitch.as_deref(),
                    )
                }
            })
            .collect();
        let lm = unsafe { VNDetectFaceLandmarksRequest::new() };
        let input = NSArray::from_retained_slice(&obs);
        unsafe { ProtocolObject::<dyn VNFaceObservationAccepting>::from_ref(&*lm).setInputFaceObservations(Some(&input)) };
        let reqs: Retained<NSArray<VNRequest>> = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(lm.clone()))]);
        handler.performRequests_error(&reqs).map_err(|e| anyhow::anyhow!("Vision: {}", e.localizedDescription()))?;
        let faces = unsafe { lm.results() }.map(|r| r.to_vec()).unwrap_or_default();
        if faces.len() != found.len() {
            anyhow::bail!("Vision returned landmarks for {} of {} faces", faces.len(), found.len());
        }
        // Capture quality for the same faces (in the same order).
        let q = unsafe { VNDetectFaceCaptureQualityRequest::new() };
        let input = NSArray::from_retained_slice(&faces);
        unsafe { ProtocolObject::<dyn VNFaceObservationAccepting>::from_ref(&*q).setInputFaceObservations(Some(&input)) };
        let reqs: Retained<NSArray<VNRequest>> = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(q.clone()))]);
        // Results needn't come back in the order the faces went in: each is matched to its face by box.
        let bbox = |o: &VNFaceObservation| {
            let b = unsafe { o.boundingBox() };
            [b.origin.x as f32 * w, h - (b.origin.y + b.size.height) as f32 * h, b.size.width as f32 * w, b.size.height as f32 * h]
        };
        let nearest = |r: [f32; 4], cands: &[[f32; 4]]| -> Option<usize> {
            let c = |r: &[f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
            (0..cands.len())
                .map(|k| (k, super::dist(c(&r), c(&cands[k]))))
                .filter(|(k, d)| *d < cands[*k][3].min(r[3]) * 0.3)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| k)
        };
        let quality: Vec<Option<f32>> = match handler.performRequests_error(&reqs) {
            Ok(()) => {
                let r = unsafe { q.results() }.map(|r| r.to_vec()).unwrap_or_default();
                let boxes: Vec<[f32; 4]> = r.iter().map(|o| bbox(o)).collect();
                faces
                    .iter()
                    .map(|f| nearest(bbox(f), &boxes).and_then(|k| unsafe { r[k].faceCaptureQuality() }).map(|n| n.floatValue()))
                    .collect()
            }
            Err(_) => vec![None; faces.len()],
        };
        let found_boxes: Vec<[f32; 4]> = found.iter().map(|d| d.rect).collect();
        let size = CGSize { width: w as f64, height: h as f64 };
        // Vision's origin is the bottom left.
        let region = |r: Option<Retained<VNFaceLandmarkRegion2D>>| -> Option<Vec<[f32; 2]>> {
            let r = r?;
            let n = unsafe { r.pointCount() };
            if n == 0 {
                return None;
            }
            let p = unsafe { r.pointsInImageOfSize(size) };
            // SAFETY: Vision returns `pointCount` points, valid while `r` lives.
            let s = unsafe { std::slice::from_raw_parts(p.as_ptr(), n) };
            Some(s.iter().map(|q| [q.x as f32, h - q.y as f32]).collect())
        };
        let mut out = Vec::new();
        for (f, quality) in faces.iter().zip(quality) {
            let Some(d) = nearest(bbox(f), &found_boxes).map(|k| &found[k]) else { continue };
            let rect = d.rect;
            let Some(lm) = (unsafe { f.landmarks() }) else { continue };
            // Vision's left/right are the image's (as drawn), not the subject's: sort by x below.
            let (Some(e1), Some(e2)) = (region(unsafe { lm.leftEye() }), region(unsafe { lm.rightEye() })) else { continue };
            let nose = region(unsafe { lm.nose() }).map(|p| centroid(&p)).unwrap_or([rect[0] + rect[2] / 2.0, rect[1] + rect[3] * 0.6]);
            let (mut a, mut b) = (e1, e2);
            if centroid(&a)[0] > centroid(&b)[0] {
                std::mem::swap(&mut a, &mut b);
            }
            let ear = contour_ear(&a).zip(contour_ear(&b)).map(|(x, y)| [x, y]);
            let all = region(unsafe { lm.allPoints() });
            let pts5 = all.as_deref().and_then(super::calibrated_five).or_else(|| five_points(
                [centroid(&a), centroid(&b)],
                [region(unsafe { lm.leftPupil() }), region(unsafe { lm.rightPupil() })],
                region(unsafe { lm.noseCrest() }),
                region(unsafe { lm.nose() }),
                region(unsafe { lm.outerLips() }),
            ));
            let deg = |v: Option<f64>| v.map(|v| v.to_degrees() as f32);
            out.push(RawFace {
                rect,
                score: d.score,
                eye_r: centroid(&a),
                eye_l: centroid(&b),
                nose,
                closed: ear.map(|e| e.map(closure)),
                ear,
                // Positive looking down, like ours (checked against the mesh's depth on CEW: r = 0.85).
                pitch: deg(d.pose[2]),
                yaw: deg(d.pose[1]),
                quality,
                pts5,
                landmarks: all,
            });
        }
        Ok(out)
    })
}

/// The five alignment points identity models expect (`people::align`), image-left first: the
/// eyes' centres (the pupils where Vision places them, else the eye contours' centroids), the nose
/// tip, and the mouth's corners (the outer lip contour's extremes along the eye line).
fn five_points(
    eyes: [[f32; 2]; 2],
    pupils: [Option<Vec<[f32; 2]>>; 2],
    crest: Option<Vec<[f32; 2]>>,
    nose: Option<Vec<[f32; 2]>>,
    lips: Option<Vec<[f32; 2]>>,
) -> Option<[[f32; 2]; 5]> {
    let mode = std::env::var("SIFTSHOT_PEOPLE_VPTS").unwrap_or_default();
    let mut e = eyes;
    if !mode.contains("centroid") {
        let mut p: Vec<[f32; 2]> = pupils.iter().filter_map(|p| p.as_ref().map(|v| centroid(v))).collect();
        if p.len() == 2 {
            p.sort_by(|a, b| a[0].total_cmp(&b[0]));
            e = [p[0], p[1]];
        }
    }
    let (ux, uy) = {
        let (dx, dy) = (e[1][0] - e[0][0], e[1][1] - e[0][1]);
        let l = (dx * dx + dy * dy).sqrt().max(1e-3);
        (dx / l, dy / l)
    };
    // Down the face: the eye line turned a quarter (image y grows downwards).
    let down = |p: &[f32; 2]| -p[0] * uy + p[1] * ux;
    let along = |p: &[f32; 2]| p[0] * ux + p[1] * uy;
    let tip = if mode.contains("nosecentroid") {
        nose.as_ref().map(|n| centroid(n))?
    } else {
        // The crest runs from the bridge to the tip: its lowest point down the face.
        crest.as_ref().or(nose.as_ref())?.iter().copied().max_by(|a, b| down(a).total_cmp(&down(b)))?
    };
    let lips = lips?;
    let left = lips.iter().copied().min_by(|a, b| along(a).total_cmp(&along(b)))?;
    let right = lips.iter().copied().max_by(|a, b| along(a).total_cmp(&along(b)))?;
    Some([e[0], e[1], tip, left, right])
}

/// Overlapping detections of one face (from the whole picture and tiles): the most confident stays.
fn nms(mut v: Vec<Found>) -> Vec<Found> {
    v.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.rect[3].total_cmp(&a.rect[3])));
    let mut keep: Vec<Found> = Vec::new();
    let c = |r: &[f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    for f in v {
        if keep.iter().all(|k| super::dist(c(&f.rect), c(&k.rect)) > k.rect[3].min(f.rect[3]) * 0.5) {
            keep.push(f);
        }
    }
    keep
}

/// Whole-picture scores: Apple's aesthetics (macOS 15+) and a feature print for similarity.
pub fn scene(img: &RgbImage) -> Scene {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let Some(cg) = cg_image(img) else { return Scene::default() };
        let handler = handler(&cg);
        let mut s = Scene::default();
        let fp = unsafe { VNGenerateImageFeaturePrintRequest::new() };
        let reqs: Retained<NSArray<VNRequest>> = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(fp.clone()))]);
        if handler.performRequests_error(&reqs).is_ok()
            && let Some(o) = unsafe { fp.results() }.and_then(|r| r.firstObject())
            && unsafe { o.elementType() } == VNElementType::Float
        {
            let d = unsafe { o.data() };
            let v: Vec<f32> = d.to_vec().as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            s.print = Print::from_f32(&v);
        }
        // Aesthetics exist from macOS 15: an older system just leaves the term off.
        if objc2::runtime::AnyClass::get(c"VNCalculateImageAestheticsScoresRequest").is_some() {
            let a = unsafe { VNCalculateImageAestheticsScoresRequest::new() };
            let reqs: Retained<NSArray<VNRequest>> = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(a.clone()))]);
            if handler.performRequests_error(&reqs).is_ok()
                && let Some(o) = unsafe { a.results() }.and_then(|r| r.firstObject())
            {
                s.aesthetic = Some(unsafe { o.overallScore() });
                s.utility = Some(unsafe { o.isUtility() });
            }
        }
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ear_of_contours() {
        // An open eye: 30 wide, 9 tall (an ellipse sampled at 8 points).
        let ell = |h: f32| {
            (0..8).map(|k| (k as f32) * std::f32::consts::TAU / 8.0).map(|t| [15.0 * t.cos(), h / 2.0 * t.sin()]).collect::<Vec<_>>()
        };
        assert!((contour_ear(&ell(9.0)).unwrap() - 0.3).abs() < 0.02);
        assert!(contour_ear(&ell(1.5)).unwrap() < 0.06);
        // Rotated contours give the same ratio.
        let rot: Vec<[f32; 2]> = ell(9.0).iter().map(|p| [p[0] * 0.8 - p[1] * 0.6, p[0] * 0.6 + p[1] * 0.8]).collect();
        assert!((contour_ear(&rot).unwrap() - 0.3).abs() < 0.02);
        assert_eq!(closure(EAR_OPEN), 0.0);
        assert_eq!(closure(EAR_SHUT), 1.0);
        assert!((closure(EAR_HALF) - 0.5).abs() < 1e-6);
        assert!(closure(0.2) < 0.5 && closure(0.1) > 0.5);
        assert!(closure(0.2) > closure(0.25) && closure(0.08) > closure(0.1));
    }
}
