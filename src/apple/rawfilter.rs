//! Raw photos through Core Image's RAW engine (`CIRAWFilter`, ADR 0023): Apple's demosaic, the
//! camera's as-shot white balance and Apple's colour matrix for the body, with sharpening and
//! detail at 0, moderate noise reduction and no tone boost, so the result is **scene-linear**
//! (linear sRGB primaries, unclipped floats). `crate::rawdev` then matches it to the camera's own
//! rendering. The frame is the camera's default crop, as stored (orientation not applied).

use objc2::rc::{Retained, autoreleasepool};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceExtendedLinearSRGB};
use objc2_core_image::{CIContext, CIImage, CIRAWFilter, kCIFormatRGBAf};
use objc2_foundation::{NSString, NSURL};
use objc2_image_io::CGImagePropertyOrientation;
use std::path::Path;

/// Noise reduction for the decode (Core Image's 0…1 amounts).
#[derive(Debug, Clone, Copy)]
pub struct Nr {
    pub luminance: f32,
    pub colour: f32,
}

/// One raw photo opened in Core Image at a scale: rows are rendered on demand (Core Image decodes
/// only the region asked for), so a 33 MP frame never sits in memory as floats.
pub struct Decoder {
    ctx: Retained<CIContext>,
    image: Retained<CIImage>,
    space: objc2_core_foundation::CFRetained<CGColorSpace>,
    x0: f64,
    top: f64,
    pub width: u32,
    pub height: u32,
}

/// Does Core Image know this file's camera? (Cheap: reads the header.)
pub fn supports(path: &Path) -> bool {
    super::enabled()
        && autoreleasepool(|_| {
            filter(path).is_some_and(|f| {
                // SAFETY: a property getter on a filter we own.
                unsafe { f.nativeSize() }.width > 0.0
            })
        })
}

fn filter(path: &Path) -> Option<Retained<CIRAWFilter>> {
    let url = NSURL::from_file_path(path)?;
    // SAFETY: a class constructor on a file URL we own.
    unsafe { CIRAWFilter::filterWithImageURL(&url) }
}

impl Decoder {
    /// The photo at `scale` (0 < scale ≤ 1 of the default crop). None if Core Image can't read it.
    pub fn open(path: &Path, scale: f32, nr: Nr) -> Option<Decoder> {
        if !super::enabled() {
            return None;
        }
        autoreleasepool(|_| {
            let f = filter(path)?;
            // SAFETY: setters on a filter we own, with values in their documented ranges.
            unsafe {
                let native = f.nativeSize();
                if native.width < 16.0 || native.height < 16.0 {
                    return None;
                }
                // As stored: the EXIF orientation is applied later, like every other picture's.
                f.setOrientation(CGImagePropertyOrientation::Up);
                f.setScaleFactor(scale.clamp(0.01, 1.0));
                // Scene-linear: no tone boost, no local tone mapping, no sharpening or detail.
                f.setBoostAmount(0.0);
                f.setBoostShadowAmount(0.0);
                if f.isLocalToneMapSupported() {
                    f.setLocalToneMapAmount(0.0);
                }
                if f.isSharpnessSupported() {
                    f.setSharpnessAmount(0.0);
                }
                if f.isDetailSupported() {
                    f.setDetailAmount(0.0);
                }
                if f.isContrastSupported() {
                    f.setContrastAmount(0.0);
                }
                if f.isLuminanceNoiseReductionSupported() {
                    f.setLuminanceNoiseReductionAmount(nr.luminance.clamp(0.0, 1.0));
                }
                if f.isColorNoiseReductionSupported() {
                    f.setColorNoiseReductionAmount(nr.colour.clamp(0.0, 1.0));
                }
                // Lenses are corrected by shotseer (`crate::lens`, from Sony's own data), never twice.
                if f.isLensCorrectionSupported() {
                    f.setLensCorrectionEnabled(false);
                }
                // Room above white: highlights the camera's JPEG clips stay as floats for the tone match.
                f.setExtendedDynamicRangeAmount(1.0);
                let image = f.outputImage()?;
                let e = image.extent();
                if !(e.size.width.is_finite() && e.size.height.is_finite()) || e.size.width < 1.0 || e.size.height < 1.0 {
                    return None;
                }
                let space = CGColorSpace::with_name(Some(kCGColorSpaceExtendedLinearSRGB))?;
                let ctx = CIContext::new();
                Some(Decoder {
                    ctx,
                    image,
                    space,
                    x0: e.origin.x,
                    top: e.origin.y + e.size.height,
                    width: e.size.width.round() as u32,
                    height: e.size.height.round() as u32,
                })
            }
        })
    }

    /// Rows `y0..y1` (from the top) as linear RGB floats, `width * 3` per row.
    pub fn rows(&self, y0: u32, y1: u32) -> Vec<f32> {
        let (w, n) = (self.width as usize, y1.saturating_sub(y0) as usize);
        let mut rgba = vec![0f32; w * n * 4];
        if n == 0 || w == 0 {
            return vec![];
        }
        autoreleasepool(|_| {
            // Core Image's origin is bottom left: rows y0..y1 from the top are this band.
            let bounds = CGRect::new(CGPoint::new(self.x0, self.top - y1 as f64), CGSize::new(w as f64, n as f64));
            // SAFETY: `rgba` holds n rows of w RGBA f32 pixels (row bytes w * 16) and outlives the call.
            unsafe {
                self.ctx.render_toBitmap_rowBytes_bounds_format_colorSpace(
                    &self.image,
                    std::ptr::NonNull::new_unchecked(rgba.as_mut_ptr().cast()),
                    (w * 16) as isize,
                    bounds,
                    kCIFormatRGBAf,
                    Some(&self.space),
                );
            }
        });
        rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    }
}

/// The camera models Core Image says it develops (for `shotseer info` and the ADR's check).
pub fn models() -> Vec<String> {
    autoreleasepool(|_| {
        // SAFETY: a class property returning an array of strings.
        let list = unsafe { CIRAWFilter::supportedCameraModels() };
        list.iter().map(|s: Retained<NSString>| s.to_string()).collect()
    })
}
