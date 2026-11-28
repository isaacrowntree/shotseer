//! Handing a photo to another app (stream G, J5-03): the picture as it looks with its edit, for the
//! clipboard (Ctrl/⌘+C), Share and drag-out. One render path with exports (`develop::render_sized`),
//! at a size other apps take without trouble.

use anyhow::{Context, Result};
use image::RgbImage;
use std::path::Path;

/// The long edge of a copied or shared picture: big enough to print a page or fill a screen, small
/// enough for chat apps and documents.
pub const LONG_EDGE: u32 = 2560;

/// The photo at `path` with its edit (crop, straighten, light, colour: `develop::effective_edit`, so
/// Lightroom's read-back when Siftshot has none), at most [`LONG_EDGE`].
pub fn picture(path: &Path) -> Result<RgbImage> {
    let edit = crate::develop::effective_edit(path);
    crate::develop::render_sized(path, &edit, &crate::develop::export::Size::LongEdge { px: LONG_EDGE })
        .with_context(|| format!("couldn't read {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mean(img: &RgbImage) -> f64 {
        img.pixels().map(|p| p.0.iter().map(|&c| c as f64).sum::<f64>() / 3.0).sum::<f64>() / (img.width() * img.height()) as f64
    }

    #[test]
    fn the_copied_picture_is_the_edited_photo_not_the_file() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("Photos");
        let day = lib.join("2026/2026-11-08");
        std::fs::create_dir_all(lib.join(".siftshot")).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        // A mid-grey 3000×2000 photo.
        let src = RgbImage::from_pixel(3000, 2000, image::Rgb([90, 90, 90]));
        let p = day.join("DSC00001.JPG");
        src.save(&p).unwrap();
        let plain = picture(&p).unwrap();
        assert_eq!(plain.dimensions(), (2560, 1707), "fits the long edge");
        // Brighter and cropped to the left half: the copy carries both.
        let e = crate::develop::Edit { exposure: 1.0, crop: Some([0.0, 0.0, 0.5, 1.0]), ..Default::default() };
        crate::develop::save_edit(&p, &e).unwrap();
        let edited = picture(&p).unwrap();
        assert_eq!(edited.dimensions(), (1500, 2000), "the crop's own pixels (never enlarged)");
        assert!(mean(&edited) > mean(&plain) + 20.0, "+1 EV is brighter: {} vs {}", mean(&edited), mean(&plain));
    }
}
