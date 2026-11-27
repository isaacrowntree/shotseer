//! A clip's first frame through AVFoundation (hardware decode, including Sony's 10-bit 4:2:2
//! HEVC): ~85 ms for a 4K 4:2:2 clip on an M3 Pro against ~2.3 s through ffmpeg in software
//! (docs/research/apple-silicon.md). Needs no ffmpeg at all.

use objc2::rc::Retained;
use objc2_av_foundation::{AVAssetImageGenerator, AVURLAsset};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::CGImage;
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_foundation::{NSError, NSURL};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// The first frame, upright (the track's rotation applied), no larger than `max` px on its long
/// edge. None if AVFoundation can't read the clip (then ffmpeg tries).
pub fn first_frame(path: &Path, max: u32) -> Option<image::RgbImage> {
    if !super::enabled() {
        return None;
    }
    let url = NSURL::from_file_path(path)?;
    let (tx, rx) = mpsc::channel::<Option<image::RgbImage>>();
    // SAFETY: AVFoundation objects used from this thread; the completion block runs once on an
    // AVFoundation queue and only converts the CGImage it is handed.
    unsafe {
        let asset: Retained<AVURLAsset> = AVURLAsset::URLAssetWithURL_options(&url, None);
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        generator.setAppliesPreferredTrackTransform(true);
        let m = max.clamp(16, 3840) as f64;
        generator.setMaximumSize(CGSize::new(m, m));
        // The first frame exactly (as ffmpeg's), not the nearest keyframe after a later time.
        generator.setRequestedTimeToleranceBefore(kCMTimeZero);
        generator.setRequestedTimeToleranceAfter(kCMTimeZero);
        let block = block2::RcBlock::new(move |img: *mut CGImage, _t: CMTime, _e: *mut NSError| {
            let rgb = img.as_ref().and_then(super::cgimage_to_rgb);
            let _ = tx.send(rgb);
        });
        generator.generateCGImageAsynchronouslyForTime_completionHandler(kCMTimeZero, &block);
        // A damaged clip or a stalled drive must not hold a thumbnail worker forever.
        let r = rx.recv_timeout(Duration::from_secs(30)).ok().flatten();
        if r.is_none() {
            generator.cancelAllCGImageGeneration();
        }
        r
    }
}
