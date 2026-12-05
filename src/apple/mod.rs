//! Apple frameworks on macOS, each a faster or better route with a fallback that degrades rather
//! than errors (ADR 0001):
//!
//! | Route | Used for | Falls back to |
//! |---|---|---|
//! | [`imageio`] (ImageIO, hardware HEVC) | HEIF/HEIC/HIF photos: thumbnails, previews, culling, AI | none on Windows: a placeholder tile with a plain sentence ([`crate::preview::undecodable`]) |
//! | [`rawfilter`] (Core Image's RAW engine) | developing raw photos from their sensor data (`crate::rawdev`) | the in-house Sony ARW decoder, then the camera's embedded picture |
//! | [`avframe`] (AVFoundation, VideoToolbox) | a clip's first frame | ffmpeg (`video::frame`), then the card's thumbnail |
//! | [`volumes`] (DiskArbitration) | card inserted / removed events | the 2 s mount-table poll |
//! | [`backup`] (`NSURLIsExcludedFromBackupKey`) | keep re-downloadable components out of Time Machine | nothing (they're backed up) |
//!
//! `SHOTSEER_APPLE=0` switches every route off, so the fallbacks can be tested on a Mac.

pub mod avframe;
pub mod backup;
pub mod imageio;
pub mod rawfilter;
pub mod volumes;

#[cfg(test)]
mod tests;

/// Are the Apple-framework routes on? (`SHOTSEER_APPLE=0` turns them off to exercise the fallbacks.)
pub fn enabled() -> bool {
    std::env::var("SHOTSEER_APPLE").as_deref() != Ok("0")
}

/// A `CGImage` → 8-bit sRGB RGB, colour-managed by Core Graphics (Display P3 HEIC, 10-bit HIF and
/// Rec.709 video frames all come out as the sRGB the rest of shotseer assumes).
pub(crate) fn cgimage_to_rgb(img: &objc2_core_graphics::CGImage) -> Option<image::RgbImage> {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceSRGB,
    };
    let (w, h) = (CGImage::width(Some(img)), CGImage::height(Some(img)));
    if w == 0 || h == 0 || (w as u64) * (h as u64) > 200_000_000 {
        return None;
    }
    // SAFETY: reading an immutable CoreGraphics constant (a CFString static).
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let mut buf = vec![0u8; w * h * 4];
    // SAFETY: `buf` holds h rows of w RGBX pixels and outlives the context, which is dropped below.
    let ctx = unsafe {
        CGBitmapContextCreate(
            buf.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            Some(&space),
            CGImageAlphaInfo::NoneSkipLast.0 | CGImageByteOrderInfo::OrderDefault.0,
        )
    }?;
    CGContext::draw_image(Some(&ctx), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)), Some(img));
    drop(ctx);
    let rgb: Vec<u8> = buf.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    image::RgbImage::from_raw(w as u32, h as u32, rgb)
}
