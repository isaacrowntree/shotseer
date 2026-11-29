//! Handing a photo to another app (stream G, J5-03): the picture as it looks with its edit, for the
//! clipboard (Ctrl/⌘+C), Share and drag-out. One render path with exports (`develop::render_sized`),
//! at a size other apps take without trouble.

use anyhow::{Context, Result, bail};
use image::RgbImage;
use std::path::{Path, PathBuf};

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

// ---------- drag-out (stream G2) ----------

/// What a drag out of Siftshot carries (to Finder, File Explorer, the desktop or another app).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
pub enum DragAs {
    /// The files as they are: every file of each shot (a RAW and its JPEG twin), its XMP sidecar
    /// (which carries the marks and the whole edit, `siftshot:Edit`, so Lightroom or another
    /// Siftshot sees them) and a clip's camera XML. The default: instant for any number of shots,
    /// lossless, nothing made.
    Originals,
    /// The pictures as they look (Copy picture's render, [`LONG_EDGE`] JPEG), made before the drag
    /// starts, so at most [`EDITED_MAX`]; clips go as their files. Alt/⌥ while dragging.
    Edited,
    // Seam (J11-02, focalcut): a `Timeline` would hand an editor an FCPXML of the dragged clips.
}

/// Most photos dragged as rendered pictures (each takes a moment to make while the mouse is held).
pub const EDITED_MAX: usize = 20;

/// The files a drag of these shots (each by any of its files) carries as [`DragAs::Originals`]:
/// each shot's media files with the same name, then their sidecars, in order, each once.
pub fn drag_files(shots: &[PathBuf]) -> Vec<PathBuf> {
    use crate::media::Kind;
    let mut out: Vec<PathBuf> = vec![];
    for p in shots {
        let (Some(dir), Some(stem)) = (p.parent(), p.file_stem().map(|s| s.to_string_lossy().to_lowercase())) else { continue };
        let mut media: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|f| f.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == stem))
            .filter(|f| matches!(crate::media::classify(f), Some(Kind::Raw | Kind::Jpeg | Kind::Video | Kind::Rendered)))
            .collect();
        media.sort();
        let side = media.first().map(|m| crate::handoff::companions(m)).unwrap_or_default();
        for f in media.into_iter().chain(side) {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}

/// The files a drag carries as [`DragAs::Edited`]: each photo rendered with its edit into `dir`
/// (`<name>.jpg`, numbered on a clash), each clip as its file. More than [`EDITED_MAX`] photos is
/// an error (drag them as files instead).
pub fn drag_edited(shots: &[PathBuf], dir: &Path) -> Result<Vec<PathBuf>> {
    let photos = shots.iter().filter(|p| crate::media::classify(p) != Some(crate::media::Kind::Video)).count();
    if photos > EDITED_MAX {
        bail!("{photos} photos are too many to drag as pictures (at most {EDITED_MAX}): drag them without Alt/⌥ as files, or Export");
    }
    std::fs::create_dir_all(dir)?;
    let mut out = vec![];
    for p in shots {
        if crate::media::classify(p) == Some(crate::media::Kind::Video) {
            out.push(p.clone());
            continue;
        }
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "photo".into());
        let mut dest = dir.join(format!("{stem}.jpg"));
        let mut n = 2;
        while dest.exists() {
            dest = dir.join(format!("{stem}-{n}.jpg"));
            n += 1;
        }
        let img = picture(p)?;
        let jpg = crate::preview::encode_jpeg(&img, 92).context("couldn't encode the picture")?;
        std::fs::write(&dest, jpg)?;
        out.push(dest);
    }
    Ok(out)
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

    #[test]
    fn a_drag_carries_each_shots_files_and_sidecars_once() {
        let d = tempfile::tempdir().unwrap();
        let day = d.path().join("2026/2026-11-08");
        std::fs::create_dir_all(&day).unwrap();
        for f in ["DSC1.ARW", "DSC1.JPG", "DSC1.xmp", "DSC2.JPG", "C0001.MP4", "C0001M01.XML", "C0001.xmp", "notes.txt"] {
            std::fs::write(day.join(f), f).unwrap();
        }
        let got = drag_files(&[day.join("DSC1.ARW"), day.join("DSC1.JPG"), day.join("C0001.MP4"), day.join("DSC2.JPG")]);
        let names: Vec<String> = got.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["DSC1.ARW", "DSC1.JPG", "DSC1.xmp", "C0001.MP4", "C0001.xmp", "C0001M01.XML", "DSC2.JPG"]);
    }

    #[test]
    fn dragged_as_pictures_photos_are_rendered_and_clips_stay_files() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("Photos");
        let day = lib.join("2026/2026-11-08");
        std::fs::create_dir_all(lib.join(".siftshot")).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let p = day.join("DSC00001.JPG");
        RgbImage::from_pixel(1200, 800, image::Rgb([90, 90, 90])).save(&p).unwrap();
        crate::develop::save_edit(&p, &crate::develop::Edit { crop: Some([0.0, 0.0, 0.5, 1.0]), ..Default::default() }).unwrap();
        let clip = day.join("C0001.MP4");
        std::fs::write(&clip, b"clip").unwrap();
        let out = d.path().join("drag");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("DSC00001.jpg"), b"an earlier drag").unwrap();
        let got = drag_edited(&[p.clone(), clip.clone()], &out).unwrap();
        assert_eq!(got, [out.join("DSC00001-2.jpg"), clip]);
        let img = image::open(&got[0]).unwrap();
        assert_eq!((img.width(), img.height()), (600, 800), "the edit's crop, not the file");
        let many: Vec<PathBuf> = (0..=EDITED_MAX).map(|_| p.clone()).collect();
        assert!(drag_edited(&many, &out).is_err(), "too many to render while the mouse is held");
    }
}
