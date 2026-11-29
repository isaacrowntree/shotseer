//! Text in pictures on Windows (stream G2): `Windows.Media.Ocr`, built into Windows 10 and 11
//! (nothing to download). It reads in the languages the user has OCR packs for (any display
//! language installs one); without one, `TryCreateFromUserProfileLanguages` fails and there's no
//! reader (degrades as on Linux, ADR 0001). Kept apart from `ocr.rs` so it can be checked for
//! Windows from any host with only the `windows` crate (no C toolchain).

use image::RgbImage;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// Whether this Windows has an OCR engine for the user's languages.
pub fn available() -> bool {
    init_thread();
    OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
}

/// WinRT on this thread (the indexer reads on rayon's threads). Already set up (or set up another
/// way by someone else) is fine: either way WinRT calls work afterwards.
fn init_thread() {
    // SAFETY: RoInitialize takes a plain enum; a second call on a thread just reports it.
    let _ = unsafe { windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED) };
}

/// The lines of text in an upright picture (scaled down to the engine's largest size first).
pub fn text_lines(img: &RgbImage) -> windows::core::Result<Vec<String>> {
    init_thread();
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let max = OcrEngine::MaxImageDimension().unwrap_or(2600).max(64);
    let (w, h) = img.dimensions();
    let scaled;
    let img = if w.max(h) > max {
        let k = max as f32 / w.max(h) as f32;
        scaled = image::imageops::resize(
            img,
            ((w as f32 * k) as u32).max(1),
            ((h as f32 * k) as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
        &scaled
    } else {
        img
    };
    let (w, h) = img.dimensions();
    // BGRA, premultiplied (opaque, so the same either way): what the engine reads.
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let buffer = CryptographicBuffer::CreateFromByteArray(&bgra)?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
        BitmapAlphaMode::Premultiplied,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut out = vec![];
    for line in result.Lines()? {
        let t = line.Text()?.to_string_lossy();
        if !t.trim().is_empty() {
            out.push(t);
        }
    }
    Ok(out)
}
