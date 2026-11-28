//! Watermarks laid over an export: a picture (a PNG logo with transparency, or any JPEG/PNG) or a line
//! of text, with the same options for both: where it sits, its width as a share of the photo's, its
//! opacity and an optional soft shadow so it reads on light and dark parts alike.
//!
//! Text is drawn with the bundled Inter SemiBold (SIL OFL 1.1, `assets/fonts/`) through `ab_glyph`
//! (glyph outlines → coverage, pure Rust). There is no text shaping: one glyph per character with the
//! font's `kern` pairs, which is right for the short Latin, Greek and Cyrillic lines a watermark is
//! ("© Ana Silva 2026"); a character the font doesn't have is refused by name rather than drawn as a box.

use super::{Corner, Watermark};
use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use anyhow::{Context, Result, bail};
use image::{GrayImage, Luma, Rgb, RgbImage, RgbaImage};

/// Inter 4.1 SemiBold (rsms/inter, SIL Open Font License 1.1; the licence is `assets/fonts/OFL.txt`,
/// reproduced in THIRD_PARTY_NOTICES.md).
const FONT: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");

fn font() -> Result<FontRef<'static>> {
    FontRef::try_from_slice(FONT).context("the watermark font couldn't be read")
}

/// The watermark's text, if it is a text watermark (a picture's otherwise).
pub(super) fn text_of(w: &Watermark) -> Option<&str> {
    w.text.as_deref().map(str::trim).filter(|t| !t.is_empty())
}

/// Characters of `text` the bundled font has no letter for (spaces and line breaks aside).
pub fn missing_glyphs(text: &str) -> Vec<char> {
    let Ok(f) = font() else { return text.chars().collect() };
    let mut out: Vec<char> = text.chars().filter(|c| !c.is_whitespace() && f.glyph_id(*c).0 == 0).collect();
    out.dedup();
    out
}

/// `text` rendered at `px` pixels per em: its coverage (0…255) on a tight canvas. Lines split on `\n`,
/// each centred under the widest.
fn text_mask(text: &str, px: f32) -> Result<GrayImage> {
    let f = font()?;
    let missing = missing_glyphs(text);
    if !missing.is_empty() {
        bail!("the watermark font has no letter for {}", missing.iter().map(|c| format!("“{c}”")).collect::<Vec<_>>().join(", "));
    }
    let scale = PxScale::from(px.max(1.0));
    let sf = f.as_scaled(scale);
    let line_h = sf.height() + sf.line_gap();
    // Each line's glyphs at their positions along a baseline at y = ascent, and its advance width.
    let lines: Vec<(Vec<ab_glyph::Glyph>, f32)> = text
        .lines()
        .map(|l| {
            let (mut x, mut prev) = (0.0f32, None);
            let mut gs = vec![];
            for c in l.chars() {
                let id = f.glyph_id(c);
                if let Some(p) = prev {
                    x += sf.kern(p, id);
                }
                gs.push(id.with_scale_and_position(scale, point(x, sf.ascent())));
                x += sf.h_advance(id);
                prev = Some(id);
            }
            (gs, x)
        })
        .collect();
    let width = lines.iter().map(|l| l.1).fold(0.0, f32::max).ceil() as u32 + 2;
    let height = (line_h * lines.len() as f32).ceil() as u32 + 2;
    let mut mask = GrayImage::new(width.max(1), height.max(1));
    for (i, (glyphs, w)) in lines.into_iter().enumerate() {
        let (dx, dy) = ((width as f32 - w) / 2.0, i as f32 * line_h + 1.0);
        for g in glyphs {
            let Some(o) = f.outline_glyph(g) else { continue }; // a space
            let b = o.px_bounds();
            o.draw(|x, y, cov| {
                let (px, py) = ((b.min.x + dx) as i64 + x as i64, (b.min.y + dy) as i64 + y as i64);
                if px >= 0 && py >= 0 && (px as u32) < mask.width() && (py as u32) < mask.height() {
                    let p = mask.get_pixel_mut(px as u32, py as u32);
                    p.0[0] = p.0[0].max((cov.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            });
        }
    }
    Ok(trim(&mask))
}

/// The mask cut to its inked pixels (the font's line height leaves room above and below).
fn trim(m: &GrayImage) -> GrayImage {
    let ink = |x: u32, y: u32| m.get_pixel(x, y).0[0] > 0;
    let rows: Vec<u32> = (0..m.height()).filter(|&y| (0..m.width()).any(|x| ink(x, y))).collect();
    let cols: Vec<u32> = (0..m.width()).filter(|&x| (0..m.height()).any(|y| ink(x, y))).collect();
    match (rows.first(), rows.last(), cols.first(), cols.last()) {
        (Some(&t), Some(&b), Some(&l), Some(&r)) => image::imageops::crop_imm(m, l, t, r - l + 1, b - t + 1).to_image(),
        _ => m.clone(),
    }
}

/// White text with the mask as its alpha, `tw` px wide (at most `max_h` tall).
fn text_mark(text: &str, tw: u32, max_h: u32) -> Result<RgbaImage> {
    // Measure at a reference size, then draw at the size that gives the width (never scale a bitmap).
    const REF: f32 = 100.0;
    let probe = text_mask(text, REF)?;
    let mut px = REF * tw as f32 / probe.width().max(1) as f32;
    let h_at = probe.height() as f32 * px / REF;
    if h_at > max_h as f32 {
        px *= max_h as f32 / h_at;
    }
    let m = text_mask(text, px)?;
    Ok(RgbaImage::from_fn(m.width(), m.height(), |x, y| image::Rgba([255, 255, 255, m.get_pixel(x, y).0[0]])))
}

/// The picture, `tw` px wide (at most `max_h` tall, keeping its shape).
fn picture_mark(path: &str, tw: u32, max_h: u32) -> Result<RgbaImage> {
    let mark = image::open(path).with_context(|| format!("reading the watermark {path}"))?.to_rgba8();
    if mark.width() == 0 || mark.height() == 0 {
        bail!("the watermark picture is empty");
    }
    let mut tw = tw.max(1);
    let mut th = ((mark.height() as f32 * tw as f32 / mark.width() as f32).round() as u32).max(1);
    if th > max_h {
        th = max_h.max(1);
        tw = ((mark.width() as f32 * th as f32 / mark.height() as f32).round() as u32).max(1);
    }
    Ok(image::imageops::resize(&mark, tw, th, image::imageops::FilterType::Lanczos3))
}

/// Where a `tw`×`th` mark's top-left corner goes on an `iw`×`ih` photo (a margin of 3% of the short side).
pub(super) fn place(corner: Corner, (iw, ih): (u32, u32), (tw, th): (u32, u32)) -> (u32, u32) {
    let m = (iw.min(ih) as f32 * 0.03).round() as u32;
    match corner {
        Corner::TopLeft => (m, m),
        Corner::TopRight => (iw.saturating_sub(tw + m), m),
        Corner::BottomLeft => (m, ih.saturating_sub(th + m)),
        Corner::BottomRight => (iw.saturating_sub(tw + m), ih.saturating_sub(th + m)),
        Corner::Centre => (iw.saturating_sub(tw) / 2, ih.saturating_sub(th) / 2),
    }
}

/// Lay the watermark over the export.
pub(super) fn apply(img: &mut RgbImage, w: &Watermark) -> Result<()> {
    let (iw, ih) = img.dimensions();
    let size = if w.size.is_finite() { w.size.clamp(0.02, 0.6) } else { 0.15 };
    let tw = ((iw as f32 * size).round() as u32).max(1);
    let mark = match text_of(w) {
        // A line of text is never more than a quarter of the photo's height; a picture half of it.
        Some(t) => text_mark(t, tw, (ih / 4).max(1))?,
        None if w.image.trim().is_empty() => bail!("choose a picture or write a text for the watermark"),
        None => picture_mark(&w.image, tw, (ih / 2).max(1))?,
    };
    let opacity = if w.opacity.is_finite() { w.opacity.clamp(0.0, 1.0) } else { 1.0 };
    let (x0, y0) = place(w.corner, (iw, ih), mark.dimensions());
    if w.shadow {
        shadow(img, &mark, (x0, y0), opacity);
    }
    over(img, &mark, (x0 as i64, y0 as i64), opacity);
    Ok(())
}

/// `mark` over `img` at `at`, its alpha times `opacity`.
fn over(img: &mut RgbImage, mark: &RgbaImage, at: (i64, i64), opacity: f32) {
    let (iw, ih) = img.dimensions();
    for (x, y, p) in mark.enumerate_pixels() {
        let (dx, dy) = (at.0 + x as i64, at.1 + y as i64);
        if dx < 0 || dy < 0 || dx >= iw as i64 || dy >= ih as i64 {
            continue;
        }
        let a = p[3] as f32 / 255.0 * opacity;
        if a <= 0.0 {
            continue;
        }
        let d = img.get_pixel_mut(dx as u32, dy as u32);
        *d = Rgb(std::array::from_fn(|i| (d[i] as f32 * (1.0 - a) + p[i] as f32 * a).round() as u8));
    }
}

/// A soft black shadow of the mark's shape, a little below and right of it.
fn shadow(img: &mut RgbImage, mark: &RgbaImage, (x0, y0): (u32, u32), opacity: f32) {
    let short = mark.width().min(mark.height()) as f32;
    let sigma = (short * 0.06).clamp(1.0, 24.0);
    let off = (short * 0.05).clamp(1.0, 16.0).round() as i64;
    let pad = (sigma * 3.0).ceil() as u32;
    let mut a = GrayImage::new(mark.width() + 2 * pad, mark.height() + 2 * pad);
    for (x, y, p) in mark.enumerate_pixels() {
        a.put_pixel(x + pad, y + pad, Luma([p[3]]));
    }
    let a = image::imageops::blur(&a, sigma);
    let s = RgbaImage::from_fn(a.width(), a.height(), |x, y| image::Rgba([0, 0, 0, a.get_pixel(x, y).0[0]]));
    over(img, &s, (x0 as i64 - pad as i64 + off, y0 as i64 - pad as i64 + off), opacity * 0.7);
}
