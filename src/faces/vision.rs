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

/// Tries of a request on Vision's own choice of device before falling back to the CPU.
const TRIES: usize = 3;

/// What to do after a failed Vision request.
#[derive(Debug, PartialEq)]
enum Next {
    /// The same again after a pause (a transient failure, e.g. the Neural Engine is busy).
    Retry(std::time::Duration),
    /// Once more on the CPU only.
    CpuOnly,
    GiveUp,
}

/// A failure that may pass: the Neural Engine out of resources ("no ANE resources (transient;
/// retry)" seen while other apps used it), its inference plan not built, a timeout.
fn transient(msg: &str) -> bool {
    let m = msg.to_lowercase();
    ["transient", "no ane resources", "anecf", "inference plan", "timed out", "resource"].iter().any(|k| m.contains(k))
}

/// After failure number `attempt` (from 1) on Vision's device (`on_cpu` false) or the CPU: retry a
/// transient failure with a growing pause (50, 200 ms) up to [`TRIES`], then (or at once for any
/// other failure) the CPU once; a CPU failure gives up.
fn next_step(on_cpu: bool, attempt: usize, msg: &str) -> Next {
    if on_cpu {
        Next::GiveUp
    } else if transient(msg) && attempt < TRIES {
        Next::Retry(std::time::Duration::from_millis(50 << (2 * (attempt - 1))))
    } else {
        Next::CpuOnly
    }
}

/// Runs `run(on_cpu)` until it succeeds or [`next_step`] gives up; the error is the last one.
fn with_retries(mut run: impl FnMut(bool) -> Result<(), String>, sleep: impl Fn(std::time::Duration)) -> anyhow::Result<()> {
    let (mut cpu, mut attempt) = (false, 1);
    loop {
        let Err(msg) = run(cpu) else { return Ok(()) };
        match next_step(cpu, attempt, &msg) {
            Next::Retry(d) => {
                sleep(d);
                attempt += 1;
            }
            Next::CpuOnly => {
                tracing::warn!("shotseer: Vision request failed ({msg}); trying on the CPU");
                (cpu, attempt) = (true, 1);
            }
            Next::GiveUp => anyhow::bail!("Vision: {msg}"),
        }
    }
}

/// Performs `reqs` together on `handler`, retrying transient failures and then on the CPU only
/// ([`with_retries`]). An error means Vision couldn't run them at all.
fn perform(handler: &VNImageRequestHandler, reqs: &[Retained<VNRequest>]) -> anyhow::Result<()> {
    let all = NSArray::from_retained_slice(reqs);
    with_retries(
        |cpu| {
            for r in reqs {
                // SAFETY: a plain property; Vision's replacement (per-stage compute devices) needs
                // Core ML's device types for the same effect.
                #[allow(deprecated)]
                unsafe {
                    r.setUsesCPUOnly(cpu)
                };
            }
            handler.performRequests_error(&all).map_err(|e| e.localizedDescription().to_string())
        },
        std::thread::sleep,
    )
}

/// One request (a `VNImageBasedRequest` subclass) as the type [`perform`] takes.
macro_rules! req {
    ($r:expr) => {
        Retained::into_super(Retained::into_super($r.clone()))
    };
}

/// Whether Vision runs here (it can be missing in a stripped-down VM or sandbox).
pub fn available() -> bool {
    let img = RgbImage::from_pixel(64, 64, image::Rgb([128, 128, 128]));
    autoreleasepool(|_| {
        let Some(cg) = cg_image(&img) else { return false };
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        let r = unsafe { VNDetectFaceRectanglesRequest::new() };
        perform(&handler(&cg), &[req!(r)]).is_ok()
    })
}

/// Vision misses faces under about a tenth of the picture's short side (measured with
/// `faceeval sizes`: 0% found at 7%, 30–38% at 10%, all at 20%), so smaller ones are looked for in
/// overlapping tiles of this share of each side, where they're 2.5× bigger. A main subject's face
/// can be 2.5% of the short side (`MAIN_MIN_SHARE`).
const TILE: f32 = 0.4;
/// Vision face rectangles below this confidence are ignored. Vision's scale isn't YuNet's: clear
/// faces score 0.6–0.8, close-ups filling the frame 0.6–0.7, and it reports nothing under ~0.58.
/// Chosen on GFIQA-20k, KonIQ-10k and CEW (docs/research/faces.md, "Detector confidence"): 0.7
/// dropped 29% of GFIQA's close-up faces; 0.6 keeps 98% without more eye flags.
pub const MIN_SCORE: f32 = 0.6;

/// How many Vision calls run at once. Vision queues work on the Neural Engine / GPU; more callers
/// than that only contend. `SHOTSEER_VISION_THREADS` overrides (0: no cap), default
/// [`default_slots`].
fn slots() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("SHOTSEER_VISION_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or_else(default_slots))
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
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let rects = unsafe { VNDetectFaceRectanglesRequest::new() };
            if *roi != [0.0, 0.0, w, h] {
                // Normalised, bottom-left origin, and strictly inside [0, 1] (rounding can overshoot).
                let (x, y) = ((roi[0] / w) as f64, (1.0 - (roi[1] + roi[3]) / h).max(0.0) as f64);
                let r =
                    CGRect::new(CGPoint::new(x, y), CGSize::new(((roi[2] / w) as f64).min(1.0 - x), ((roi[3] / h) as f64).min(1.0 - y)));
                // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                unsafe { rects.setRegionOfInterest(r) };
            }
            rects
        })
        .collect();
    // All regions in one perform: Vision prepares the picture once for them.
    let all: Vec<Retained<VNRequest>> = reqs.iter().map(|r| req!(r)).collect();
    perform(handler, &all)?;
    // Boxes are normalised to the whole picture even with a region set (checked with
    // `faceeval sizes`), origin bottom left.
    Ok(reqs
        .iter()
        .map(|rects| {
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let revision = unsafe { rects.revision() };
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            unsafe { rects.results() }
                .map(|r| r.to_vec())
                .unwrap_or_default()
                .iter()
                .map(|f| {
                    // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                    let b = unsafe { f.boundingBox() };
                    let num = |n: Option<Retained<objc2_foundation::NSNumber>>| n.map(|n| n.doubleValue());
                    Found {
                        rect: [
                            b.origin.x as f32 * w,
                            h - (b.origin.y + b.size.height) as f32 * h,
                            b.size.width as f32 * w,
                            b.size.height as f32 * h,
                        ],
                        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                        score: unsafe { f.confidence() },
                        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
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
            for tile in rects_in(&handler, (w, h), &tiles)? {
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
                // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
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
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        let lm = unsafe { VNDetectFaceLandmarksRequest::new() };
        let input = NSArray::from_retained_slice(&obs);
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        unsafe { ProtocolObject::<dyn VNFaceObservationAccepting>::from_ref(&*lm).setInputFaceObservations(Some(&input)) };
        perform(&handler, &[req!(lm)])?;
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        let faces = unsafe { lm.results() }.map(|r| r.to_vec()).unwrap_or_default();
        if faces.len() != found.len() {
            anyhow::bail!("Vision returned landmarks for {} of {} faces", faces.len(), found.len());
        }
        // Capture quality for the same faces.
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        let q = unsafe { VNDetectFaceCaptureQualityRequest::new() };
        let input = NSArray::from_retained_slice(&faces);
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        unsafe { ProtocolObject::<dyn VNFaceObservationAccepting>::from_ref(&*q).setInputFaceObservations(Some(&input)) };
        perform(&handler, &[req!(q)])?;
        // Results needn't come back in the order the faces went in: each is matched to its face by box.
        let bbox = |o: &VNFaceObservation| {
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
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
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        let r = unsafe { q.results() }.map(|r| r.to_vec()).unwrap_or_default();
        let boxes: Vec<[f32; 4]> = r.iter().map(|o| bbox(o)).collect();
        let quality: Vec<Option<f32>> = faces
            .iter()
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            .map(|f| nearest(bbox(f), &boxes).and_then(|k| unsafe { r[k].faceCaptureQuality() }).map(|n| n.floatValue()))
            .collect();
        let found_boxes: Vec<[f32; 4]> = found.iter().map(|d| d.rect).collect();
        let size = CGSize { width: w as f64, height: h as f64 };
        // Vision's origin is the bottom left.
        let region = |r: Option<Retained<VNFaceLandmarkRegion2D>>| -> Option<Vec<[f32; 2]>> {
            let r = r?;
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let n = unsafe { r.pointCount() };
            if n == 0 {
                return None;
            }
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let p = unsafe { r.pointsInImageOfSize(size) };
            // SAFETY: Vision returns `pointCount` points, valid while `r` lives.
            let s = unsafe { std::slice::from_raw_parts(p.as_ptr(), n) };
            Some(s.iter().map(|q| [q.x as f32, h - q.y as f32]).collect())
        };
        let mut out = Vec::new();
        for (f, quality) in faces.iter().zip(quality) {
            let Some(d) = nearest(bbox(f), &found_boxes).map(|k| &found[k]) else { continue };
            let rect = d.rect;
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let Some(lm) = (unsafe { f.landmarks() }) else { continue };
            // Vision's left/right are the image's (as drawn), not the subject's: sort by x below.
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let (Some(e1), Some(e2)) = (region(unsafe { lm.leftEye() }), region(unsafe { lm.rightEye() })) else { continue };
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let nose = region(unsafe { lm.nose() }).map(|p| centroid(&p)).unwrap_or([rect[0] + rect[2] / 2.0, rect[1] + rect[3] * 0.6]);
            let (mut a, mut b) = (e1, e2);
            if centroid(&a)[0] > centroid(&b)[0] {
                std::mem::swap(&mut a, &mut b);
            }
            let ear = contour_ear(&a).zip(contour_ear(&b)).map(|(x, y)| [x, y]);
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let all = region(unsafe { lm.allPoints() });
            let pts5 = all.as_deref().and_then(super::calibrated_five).or_else(|| {
                five_points(
                    [centroid(&a), centroid(&b)],
                    // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                    [region(unsafe { lm.leftPupil() }), region(unsafe { lm.rightPupil() })],
                    // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                    region(unsafe { lm.nose() }),
                    // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                    region(unsafe { lm.outerLips() }),
                )
            });
            // The parts outlined for the face retouch's skin mask (`develop::skin`): eyes and brows
            // image-left first, as the eyes above.
            let regions = (|| {
                // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                let contour = region(unsafe { lm.faceContour() })?;
                // SAFETY: as above.
                let (b1, b2) = (region(unsafe { lm.leftEyebrow() })?, region(unsafe { lm.rightEyebrow() })?);
                let brows = if centroid(&b1)[0] > centroid(&b2)[0] { [b2, b1] } else { [b1, b2] };
                Some(super::Regions {
                    contour,
                    closed: false,
                    eyes: [a.clone(), b.clone()],
                    brows,
                    // SAFETY: as above.
                    lips: region(unsafe { lm.outerLips() })?,
                    // SAFETY: as above.
                    nose: region(unsafe { lm.nose() })?,
                })
            })();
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
                regions,
            });
        }
        Ok(out)
    })
}

/// The five alignment points identity models expect (`people::align`), image-left first, when
/// Vision's landmarks aren't the 76-point constellation [`super::calibrated_five`] knows: the
/// pupils (else the eye contours' centres), the nose region's centre, and the outer lip
/// contour's extremes along the eye line. Rougher than the calibrated mapping.
fn five_points(
    eyes: [[f32; 2]; 2],
    pupils: [Option<Vec<[f32; 2]>>; 2],
    nose: Option<Vec<[f32; 2]>>,
    lips: Option<Vec<[f32; 2]>>,
) -> Option<[[f32; 2]; 5]> {
    let mut e = eyes;
    let mut p: Vec<[f32; 2]> = pupils.iter().filter_map(|p| p.as_ref().map(|v| centroid(v))).collect();
    if p.len() == 2 {
        p.sort_by(|a, b| a[0].total_cmp(&b[0]));
        e = [p[0], p[1]];
    }
    let (dx, dy) = (e[1][0] - e[0][0], e[1][1] - e[0][1]);
    let l = (dx * dx + dy * dy).sqrt().max(1e-3);
    let along = |q: &[f32; 2]| (q[0] * dx + q[1] * dy) / l;
    let tip = centroid(nose.as_ref()?);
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

/// Whole-picture scores: Apple's aesthetics (macOS 15+) and a feature print for similarity. An
/// error means a request failed even after retrying ([`perform`]), so the photo is measured again.
pub fn scene(img: &RgbImage) -> anyhow::Result<Scene> {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let cg = cg_image(img).ok_or_else(|| anyhow::anyhow!("couldn't make a CGImage"))?;
        let handler = handler(&cg);
        let mut s = Scene::default();
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        let fp = unsafe { VNGenerateImageFeaturePrintRequest::new() };
        perform(&handler, &[req!(fp)])?;
        // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
        if let Some(o) = unsafe { fp.results() }.and_then(|r| r.firstObject())
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            && unsafe { o.elementType() } == VNElementType::Float
        {
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let d = unsafe { o.data() };
            let v: Vec<f32> = d.to_vec().as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            s.print = Print::from_f32(&v);
        }
        // Aesthetics exist from macOS 15: an older system just leaves the term off.
        if objc2::runtime::AnyClass::get(c"VNCalculateImageAestheticsScoresRequest").is_some() {
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let a = unsafe { VNCalculateImageAestheticsScoresRequest::new() };
            perform(&handler, &[req!(a)])?;
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            if let Some(o) = unsafe { a.results() }.and_then(|r| r.firstObject()) {
                // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                s.aesthetic = Some(unsafe { o.overallScore() });
                // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
                s.utility = Some(unsafe { o.isUtility() });
            }
        }
        Ok(s)
    })
}

/// Stream G (G-X4, named hunk): the lines of text in a picture (race bibs, signs, name cards), by
/// Vision's text recognition at its accurate level, without language correction (bib numbers and
/// names aren't dictionary words). Lines Vision is unsure of (confidence < 0.3) are left out.
pub fn text_lines(img: &RgbImage) -> anyhow::Result<Vec<String>> {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let cg = cg_image(img).ok_or_else(|| anyhow::anyhow!("couldn't make a CGImage"))?;
        let handler = handler(&cg);
        let r = VNRecognizeTextRequest::new();
        r.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        r.setUsesLanguageCorrection(false);
        perform(&handler, &[req!(r)])?;
        let mut out = Vec::new();
        for o in r.results().map(|a| a.to_vec()).unwrap_or_default() {
            if let Some(c) = o.topCandidates(1).firstObject()
                && c.confidence() >= 0.3
            {
                out.push(c.string().to_string());
            }
        }
        Ok(out)
    })
}

/// Vision's person segmentation of the picture behind `handler` at `quality`, at Vision's own size
/// (0…255). None when it can't run.
fn segmentation(handler: &VNImageRequestHandler, quality: VNGeneratePersonSegmentationRequestQualityLevel) -> Option<image::GrayImage> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_OneComponent8,
    };
    // SAFETY: objc2 Vision / Core Video bindings on objects this function holds; the pixel buffer
    // is read only while locked, within its rows.
    unsafe {
        let seg = VNGeneratePersonSegmentationRequest::new();
        seg.setQualityLevel(quality);
        seg.setOutputPixelFormat(kCVPixelFormatType_OneComponent8);
        perform(handler, &[Retained::into_super(req!(seg))]).ok()?;
        let o = seg.results().and_then(|r| r.firstObject())?;
        let buf = o.pixelBuffer();
        if CVPixelBufferLockBaseAddress(&buf, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let (mw, mh, row) = (CVPixelBufferGetWidth(&buf), CVPixelBufferGetHeight(&buf), CVPixelBufferGetBytesPerRow(&buf));
        let base = CVPixelBufferGetBaseAddress(&buf) as *const u8;
        let out = (!base.is_null() && mw > 0 && mh > 0).then(|| {
            let bytes = std::slice::from_raw_parts(base, row * mh);
            image::GrayImage::from_fn(mw as u32, mh as u32, |x, y| image::Luma([bytes[y as usize * row + x as usize]]))
        });
        CVPixelBufferUnlockBaseAddress(&buf, CVPixelBufferLockFlags::ReadOnly);
        out
    }
}

/// A pixel buffer's one plane as 8 bits: one-component 8-bit as it is (a mask's levels), 32-bit float 0…1 (saliency) scaled to 0…255. None for other formats.
///
/// # Safety
/// `buf` must be a valid Core Video pixel buffer (Vision's result).
unsafe fn plane(buf: &objc2_core_video::CVPixelBuffer) -> Option<image::GrayImage> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
        CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        kCVPixelFormatType_OneComponent8, kCVPixelFormatType_OneComponent32Float,
    };
    let fmt = CVPixelBufferGetPixelFormatType(buf);
    if fmt != kCVPixelFormatType_OneComponent8 && fmt != kCVPixelFormatType_OneComponent32Float {
        return None;
    }
    // SAFETY: the buffer is read only while locked, within its rows.
    unsafe {
        if CVPixelBufferLockBaseAddress(buf, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let (mw, mh, row) = (CVPixelBufferGetWidth(buf), CVPixelBufferGetHeight(buf), CVPixelBufferGetBytesPerRow(buf));
        let base = CVPixelBufferGetBaseAddress(buf) as *const u8;
        let out = (!base.is_null() && mw > 0 && mh > 0).then(|| {
            let bytes = std::slice::from_raw_parts(base, row * mh);
            image::GrayImage::from_fn(mw as u32, mh as u32, |x, y| {
                let at = y as usize * row;
                if fmt == kCVPixelFormatType_OneComponent8 {
                    image::Luma([bytes[at + x as usize]])
                } else {
                    let i = at + x as usize * 4;
                    let v = f32::from_ne_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                    image::Luma([(v.clamp(0.0, 1.0) * 255.0).round() as u8])
                }
            })
        });
        CVPixelBufferUnlockBaseAddress(buf, CVPixelBufferLockFlags::ReadOnly);
        out
    }
}

/// Stream AUTOFIX: where the eye goes in a picture (Vision's attention-based saliency, 0…255, at
/// its own small size), for telling the subject from the crowd (`develop::people`). None when the
/// request gives nothing.
pub fn saliency(img: &RgbImage) -> anyhow::Result<Option<image::GrayImage>> {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let cg = cg_image(img).ok_or_else(|| anyhow::anyhow!("couldn't make a CGImage"))?;
        // SAFETY: objc2 Vision bindings on objects this function holds; the pixel buffer is
        // Vision's result, read by `plane`.
        unsafe {
            let sal = VNGenerateAttentionBasedSaliencyImageRequest::new();
            perform(&handler(&cg), &[req!(sal)])?;
            Ok(sal.results().and_then(|r| r.firstObject()).and_then(|o| plane(&o.pixelBuffer())))
        }
    })
}

/// Stream AUTOFACE: the people in a picture as a matte (Vision's person segmentation at its accurate
/// quality, 0…255, at Vision's own size), for the subject lift that follows the person outline.
pub fn person_matte(img: &RgbImage) -> anyhow::Result<Option<image::GrayImage>> {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let cg = cg_image(img).ok_or_else(|| anyhow::anyhow!("couldn't make a CGImage"))?;
        Ok(segmentation(&handler(&cg), VNGeneratePersonSegmentationRequestQualityLevel::Accurate))
    })
}

/// Stream AUTOFACE: what Vision sees of the people in a picture, for face keep-outs (`heads`): every
/// face rectangle (the latest revision, which finds profiles; no confidence cut here), upper-body
/// rectangles, the head joints of each body pose, and (with `segment`) the person segmentation mask
/// at Vision's balanced quality. Boxes and points in px of `img`, top-left origin.
pub fn people(img: &RgbImage, segment: bool) -> anyhow::Result<super::heads::Seen> {
    let _turn = VisionSlot::take();
    autoreleasepool(|_| {
        let cg = cg_image(img).ok_or_else(|| anyhow::anyhow!("couldn't make a CGImage"))?;
        let handler = handler(&cg);
        let (w, h) = (img.width() as f32, img.height() as f32);
        let px = |b: CGRect| {
            [b.origin.x as f32 * w, h - (b.origin.y + b.size.height) as f32 * h, b.size.width as f32 * w, b.size.height as f32 * h]
        };
        let mut seen = super::heads::Seen { w: img.width(), h: img.height(), ..Default::default() };
        // SAFETY: objc2 Vision bindings on objects this function holds (unsafe only as generated); no
        // pointer, lifetime or thread requirements.
        unsafe {
            let faces = VNDetectFaceRectanglesRequest::new();
            let bodies = VNDetectHumanRectanglesRequest::new();
            bodies.setUpperBodyOnly(true);
            let pose = VNDetectHumanBodyPoseRequest::new();
            perform(&handler, &[req!(faces), req!(bodies), req!(pose)])?;
            for f in faces.results().map(|r| r.to_vec()).unwrap_or_default() {
                seen.faces.push(super::heads::Cue { rect: px(f.boundingBox()), score: f.confidence() });
            }
            for b in bodies.results().map(|r| r.to_vec()).unwrap_or_default() {
                seen.bodies.push(super::heads::Cue { rect: px(b.boundingBox()), score: b.confidence() });
            }
            let names: [(&VNHumanBodyPoseObservationJointName, &str); 16] = [
                (VNHumanBodyPoseObservationJointNameNose, "nose"),
                (VNHumanBodyPoseObservationJointNameLeftEye, "left_eye"),
                (VNHumanBodyPoseObservationJointNameRightEye, "right_eye"),
                (VNHumanBodyPoseObservationJointNameLeftEar, "left_ear"),
                (VNHumanBodyPoseObservationJointNameRightEar, "right_ear"),
                (VNHumanBodyPoseObservationJointNameNeck, "neck"),
                (VNHumanBodyPoseObservationJointNameLeftShoulder, "left_shoulder"),
                (VNHumanBodyPoseObservationJointNameRightShoulder, "right_shoulder"),
                // The body, for telling people apart (stream AUTOFIX, `develop::people`).
                (VNHumanBodyPoseObservationJointNameLeftElbow, "left_elbow"),
                (VNHumanBodyPoseObservationJointNameRightElbow, "right_elbow"),
                (VNHumanBodyPoseObservationJointNameLeftWrist, "left_wrist"),
                (VNHumanBodyPoseObservationJointNameRightWrist, "right_wrist"),
                (VNHumanBodyPoseObservationJointNameLeftHip, "left_hip"),
                (VNHumanBodyPoseObservationJointNameRightHip, "right_hip"),
                (VNHumanBodyPoseObservationJointNameLeftKnee, "left_knee"),
                (VNHumanBodyPoseObservationJointNameRightKnee, "right_knee"),
            ];
            for o in pose.results().map(|r| r.to_vec()).unwrap_or_default() {
                let mut joints = vec![];
                for (n, name) in names {
                    if let Ok(p) = o.recognizedPointForJointName_error(n) {
                        let c = p.confidence();
                        if c > 0.0 {
                            let l = p.location();
                            joints.push(super::heads::Joint { name: name.into(), at: [l.x as f32 * w, h - l.y as f32 * h], score: c });
                        }
                    }
                }
                if !joints.is_empty() {
                    seen.poses.push(super::heads::Pose { joints, score: o.confidence() });
                }
            }
            if segment && let Some(full) = segmentation(&handler, VNGeneratePersonSegmentationRequestQualityLevel::Balanced) {
                seen.mask = Some(super::heads::PersonMask::from_gray(&full, img.width(), img.height()));
            }
        }
        Ok(seen)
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

    /// The retry decision, with Vision's failures faked: transient ones are retried with a growing
    /// pause, then tried on the CPU; others go to the CPU at once; a CPU failure gives up.
    #[test]
    fn failed_requests_are_retried_then_tried_on_the_cpu() {
        use std::cell::RefCell;
        use std::time::Duration;
        const ANE: &str = "Could not build inference plan - ANECF error: failed to load ANE model … Program load failed — no ANE resources (transient; retry)";
        assert!(transient(ANE));
        assert!(!transient("The operation couldn't be completed. Invalid argument"));
        assert_eq!(next_step(false, 1, ANE), Next::Retry(Duration::from_millis(50)));
        assert_eq!(next_step(false, 2, ANE), Next::Retry(Duration::from_millis(200)));
        assert_eq!(next_step(false, TRIES, ANE), Next::CpuOnly);
        assert_eq!(next_step(false, 1, "Invalid argument"), Next::CpuOnly);
        assert_eq!(next_step(true, 1, ANE), Next::GiveUp);

        // Runs a script of outcomes; records each try's device and each pause.
        let run = |script: &[Result<(), &str>]| {
            let (tries, pauses) = (RefCell::new(vec![]), RefCell::new(vec![]));
            let mut it = script.iter();
            let r = with_retries(
                |cpu| {
                    tries.borrow_mut().push(cpu);
                    it.next().expect("tried more often than scripted").map_err(str::to_string)
                },
                |d| pauses.borrow_mut().push(d.as_millis()),
            );
            (r.map_err(|e| e.to_string()), tries.into_inner(), pauses.into_inner())
        };
        // Busy once, then fine: one pause, still on Vision's device.
        assert_eq!(run(&[Err(ANE), Ok(())]), (Ok(()), vec![false, false], vec![50]));
        // Busy three times: the CPU does it.
        assert_eq!(run(&[Err(ANE), Err(ANE), Err(ANE), Ok(())]), (Ok(()), vec![false, false, false, true], vec![50, 200]));
        // Busy throughout: an error (the caller stores no faces), never an empty success.
        let (r, tries, _) = run(&[Err(ANE), Err(ANE), Err(ANE), Err(ANE)]);
        assert!(r.is_err_and(|e| e.contains("no ANE resources")));
        assert_eq!(tries, vec![false, false, false, true]);
        // Any other failure: straight to the CPU, no pauses.
        assert_eq!(run(&[Err("Invalid argument"), Ok(())]), (Ok(()), vec![false, true], vec![]));
    }

    /// The CPU fallback really runs Vision's requests: the fixture portrait's face is found with
    /// every request forced onto the CPU. Skips where Vision can't run.
    #[test]
    fn requests_run_on_the_cpu_too() {
        if !available() {
            eprintln!("Vision unavailable: skipped");
            return;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces/armstrong.jpg");
        let img = image::open(&path).unwrap().to_rgb8();
        autoreleasepool(|_| {
            let cg = cg_image(&img).unwrap();
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let r = unsafe { VNDetectFaceRectanglesRequest::new() };
            #[allow(deprecated)]
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            unsafe {
                r.setUsesCPUOnly(true)
            };
            let all: Vec<Retained<VNRequest>> = vec![req!(r)];
            handler(&cg).performRequests_error(&NSArray::from_retained_slice(&all)).unwrap();
            // SAFETY: an objc2 Vision binding on objects this function holds (unsafe only as generated); no pointer, lifetime or thread requirements.
            let n = unsafe { r.results() }.map(|r| r.len()).unwrap_or(0);
            assert_eq!(n, 1);
        });
    }
}
