//! Photos through ImageIO: HEIF / HEIC / Sony HIF (HEVC-coded, which the Rust JPEG decoder can't
//! read). ImageIO decodes HEVC on the media engine, keeps 10-bit HIF's range until the final
//! conversion to sRGB, and reads the orientation from the file.

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL};
use objc2_image_io::{
    CGImageSource, kCGImagePropertyOrientation, kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceShouldCacheImmediately, kCGImageSourceThumbnailMaxPixelSize,
};
use std::path::Path;

/// The photo no larger than `max` px on its long edge, as stored (before its orientation is
/// applied), and that orientation (1…8). None if ImageIO can't read it.
pub fn decode(path: &Path, max: u32) -> Option<(image::RgbImage, u16)> {
    if !super::enabled() {
        return None;
    }
    let url = CFURL::from_file_path(path)?;
    // SAFETY: plain CoreFoundation / ImageIO calls on objects we own; the key statics are constants.
    unsafe {
        let src = CGImageSource::with_url(&url, None)?;
        if src.count() == 0 {
            return None;
        }
        let orientation = src
            .properties_at_index(0, None)
            .and_then(|p| {
                let p: CFRetained<CFDictionary<CFString, CFType>> = CFRetained::cast_unchecked(p);
                p.get(kCGImagePropertyOrientation)
            })
            .and_then(|v| v.downcast::<CFNumber>().ok())
            .and_then(|n| n.as_i32())
            .filter(|o| (1..=8).contains(o))
            .unwrap_or(1) as u16;
        let size = CFNumber::new_i64(max.clamp(16, 16384) as i64);
        let yes = CFBoolean::new(true);
        let no = CFBoolean::new(false);
        let keys: [&CFString; 4] = [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceThumbnailMaxPixelSize,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCacheImmediately,
        ];
        let values: [&CFType; 4] = [yes.as_ref(), size.as_ref(), no.as_ref(), yes.as_ref()];
        let opts = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        let img = src.thumbnail_at_index(0, Some(opts.as_opaque()))?;
        Some((super::cgimage_to_rgb(&img)?, orientation))
    }
}

/// Does ImageIO read an ISO 21496-1 gain map in the file at `path` (an HDR photo: ADR 0029)? False
/// with the Apple routes off.
pub fn has_gain_map(path: &Path) -> bool {
    if !super::enabled() {
        return false;
    }
    let Some(url) = CFURL::from_file_path(path) else { return false };
    // SAFETY: plain ImageIO calls on objects we own; the key static is a constant.
    unsafe {
        let Some(src) = CGImageSource::with_url(&url, None) else { return false };
        src.count() > 0 && src.auxiliary_data_info_at_index(0, objc2_image_io::kCGImageAuxiliaryDataTypeISOGainMap).is_some()
    }
}
