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
use serde::{Deserialize, Serialize};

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
    if is_svg_path(path) {
        return svg_mark(path, tw, max_h);
    }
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

fn is_svg_path(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// An SVG parsed (filters, masks, gradients; text is not drawn: a logo's lettering is outlines).
fn svg_tree(bytes: &[u8]) -> Result<resvg::usvg::Tree> {
    resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).map_err(|e| anyhow::anyhow!("not a usable SVG: {e}"))
}

/// An SVG drawn at `tw` px wide (at most `max_h` tall), so it's sharp at every export size.
fn svg_mark(path: &str, tw: u32, max_h: u32) -> Result<RgbaImage> {
    svg_mark_bytes(&std::fs::read(path).with_context(|| format!("reading the watermark {path}"))?, tw, max_h)
}

fn svg_mark_bytes(svg: &[u8], tw: u32, max_h: u32) -> Result<RgbaImage> {
    let tree = svg_tree(svg)?;
    let (sw, sh) = (tree.size().width(), tree.size().height());
    if !(sw > 0.0 && sh > 0.0) {
        bail!("the watermark SVG has no size");
    }
    let mut k = tw.max(1) as f32 / sw;
    if sh * k > max_h.max(1) as f32 {
        k = max_h.max(1) as f32 / sh;
    }
    let (w, h) = (((sw * k).round() as u32).max(1), ((sh * k).round() as u32).max(1));
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).context("the watermark is too large")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    // tiny-skia's pixels are premultiplied; `over` wants straight alpha.
    let px: Vec<u8> = pm
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    RgbaImage::from_raw(w, h, px).context("the watermark SVG couldn't be drawn")
}

/// An SVG (bytes) drawn as a PNG `width` px wide, keeping its transparency: for a destination
/// that can't draw SVG itself (Nexxara's gallery watermark).
pub fn svg_to_png(svg: &[u8], width: u32) -> Result<Vec<u8>> {
    let img = svg_mark_bytes(svg, width, width.saturating_mul(4))?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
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

/// One of your watermarks (Settings › Watermarks, `siftshot watermark`): set once, laid by Export
/// and Publish while it's on. Several can go on one photo (a studio logo bottom left, an event's
/// bottom right). A picture is Siftshot's own copy (`<data>/siftshot/watermarks/<blake3>.png|svg`,
/// [`store_picture`]), so it survives the original being deleted from Downloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct SavedWatermark {
    /// What it's called ("logo", "Festival"): the picture's file name or the text, unless named.
    pub name: String,
    /// Siftshot's copy of the picture (empty for a text watermark).
    pub image: String,
    /// A text watermark's text (set: text, not the picture).
    pub text: Option<String>,
    pub corner: Corner,
    /// Its width as a share of the photo's width (0.02…0.6).
    pub size: f64,
    /// 0.05…1.
    pub opacity: f64,
    pub shadow: bool,
    /// Laid on exports and publishing (the Export sheet starts with it ticked).
    pub on: bool,
}

impl Default for SavedWatermark {
    fn default() -> Self {
        SavedWatermark {
            name: String::new(),
            image: String::new(),
            text: None,
            corner: Corner::BottomRight,
            size: 0.15,
            opacity: 0.8,
            shadow: false,
            on: true,
        }
    }
}

impl SavedWatermark {
    /// The watermark an export lays down.
    pub fn watermark(&self) -> Watermark {
        Watermark {
            image: self.image.clone(),
            text: self.text.clone().filter(|t| !t.trim().is_empty()),
            corner: self.corner,
            size: self.size as f32,
            opacity: self.opacity as f32,
            shadow: self.shadow,
        }
    }

    /// Check it can be drawn (text in the font, the picture still there), name it if it has no name,
    /// and keep its numbers in range (two decimals: 12%, 85%).
    pub fn checked(mut self) -> Result<SavedWatermark> {
        let two = |v: f64| (v * 100.0).round() / 100.0;
        self.size = if self.size.is_finite() { two(self.size.clamp(0.02, 0.6)) } else { 0.15 };
        self.opacity = if self.opacity.is_finite() { two(self.opacity.clamp(0.05, 1.0)) } else { 0.8 };
        self.text = self.text.filter(|t| !t.trim().is_empty());
        self.name = self.name.trim().to_string();
        match &self.text {
            Some(t) => {
                let missing = missing_glyphs(t);
                if !missing.is_empty() {
                    bail!(
                        "the watermark font has no letter for {}",
                        missing.iter().map(|c| format!("“{c}”")).collect::<Vec<_>>().join(", ")
                    );
                }
                if self.name.is_empty() {
                    self.name = t.lines().next().unwrap_or_default().chars().take(40).collect();
                }
            }
            None if self.image.trim().is_empty() => bail!("choose a picture or write a text for the watermark"),
            None if !std::path::Path::new(&self.image).is_file() => bail!("the watermark picture {} isn't there any more", self.image),
            None if self.name.is_empty() => self.name = "Watermark".into(),
            None => {}
        }
        Ok(self)
    }
}

/// The watermarks of `list` that are on, as an export lays them (in list order: a later one is drawn
/// over an earlier one in the same corner). One that can't be drawn any more is an error.
pub fn active(list: &[SavedWatermark]) -> Result<Vec<Watermark>> {
    list.iter().filter(|w| w.on).map(|w| w.clone().checked().map(|w| w.watermark())).collect()
}

/// The `n`th watermark (1-based) or the one with this name (any case).
pub fn find(list: &[SavedWatermark], which: &str) -> Option<usize> {
    if let Ok(n) = which.trim().parse::<usize>()
        && (1..=list.len()).contains(&n)
    {
        return Some(n - 1);
    }
    list.iter().position(|w| w.name.eq_ignore_ascii_case(which.trim()))
}

/// Where Siftshot keeps its copies of watermark pictures: `SIFTSHOT_WATERMARKS`, else beside the
/// settings under a test instance, else `<data>/siftshot/watermarks`.
pub fn watermarks_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("SIFTSHOT_WATERMARKS") {
        return d.into();
    }
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() {
        return crate::config::Settings::path().with_file_name("watermarks");
    }
    dirs::data_local_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("siftshot").join("watermarks")
}

/// Copy a PNG, JPEG or SVG into `dir` named by the BLAKE3 of its bytes and return the copy's path.
/// A PNG is copied byte for byte (its transparency kept) as `.png`, a JPEG stored as a PNG of its
/// pixels, an SVG kept as it is (`.svg`, drawn at each export's size). Anything else is refused. A
/// picture already in `dir` is returned as it is.
pub fn store_picture(src: &std::path::Path, dir: &std::path::Path) -> Result<std::path::PathBuf> {
    let (out, bytes) = picture_copy(src, dir)?;
    if let Some(b) = bytes
        && !out.is_file()
    {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        crate::records::write_atomic(&out, &b).with_context(|| format!("writing {}", out.display()))?;
    }
    Ok(out)
}

/// Where [`store_picture`] would keep `src`, checking it's a PNG, JPEG or SVG, without writing anything.
pub fn planned_copy(src: &std::path::Path, dir: &std::path::Path) -> Result<std::path::PathBuf> {
    picture_copy(src, dir).map(|(p, _)| p)
}

/// The copy's path, and its bytes (None: `src` is already Siftshot's copy).
fn picture_copy(src: &std::path::Path, dir: &std::path::Path) -> Result<(std::path::PathBuf, Option<Vec<u8>>)> {
    if src.parent().is_some_and(|p| p == dir) && src.is_file() {
        return Ok((src.to_path_buf(), None));
    }
    let bytes = std::fs::read(src).with_context(|| format!("reading {}", src.display()))?;
    let hash = blake3::hash(&bytes).to_hex();
    let format = image::guess_format(&bytes).ok();
    if format.is_none() && is_svg_path(&src.to_string_lossy()) {
        let tree = svg_tree(&bytes).with_context(|| format!("{} couldn't be read", src.display()))?;
        if !(tree.size().width() > 0.0 && tree.size().height() > 0.0) {
            bail!("the watermark SVG has no size");
        }
        return Ok((dir.join(format!("{hash}.svg")), Some(bytes)));
    }
    if !matches!(format, Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
        bail!("{} isn't a PNG, JPEG or SVG picture (a PNG or SVG keeps a logo's transparent background)", src.display());
    }
    let img = image::load_from_memory(&bytes).with_context(|| format!("{} couldn't be read as a picture", src.display()))?;
    if img.width() == 0 || img.height() == 0 {
        bail!("the watermark picture is empty");
    }
    let png = if format == Some(image::ImageFormat::Png) {
        bytes
    } else {
        let mut out = std::io::Cursor::new(Vec::new());
        img.to_rgb8().write_to(&mut out, image::ImageFormat::Png).context("converting the JPEG to PNG")?;
        out.into_inner()
    };
    Ok((dir.join(format!("{hash}.png")), Some(png)))
}

/// `marks` on a sample photo (a light sky over a dark ground, so they show on both), as a JPEG:
/// the Settings sheet's live preview of all of them together.
pub fn sample(marks: &[Watermark], width: u32) -> Result<Vec<u8>> {
    let iw = width.clamp(160, 1600);
    let ih = iw * 2 / 3;
    let mut img = RgbImage::from_fn(iw, ih, |x, y| {
        let (fx, fy) = (x as f32 / iw as f32, y as f32 / ih as f32);
        let horizon = 0.62 + 0.05 * (fx * 6.0).sin();
        let c = if fy < horizon {
            let t = fy / horizon;
            [(200.0 - 60.0 * t) as u8, (215.0 - 40.0 * t) as u8, (235.0 - 10.0 * t) as u8]
        } else {
            let t = (fy - horizon) / (1.0 - horizon);
            [(70.0 - 40.0 * t) as u8, (80.0 - 45.0 * t) as u8, (60.0 - 35.0 * t) as u8]
        };
        Rgb(c)
    });
    for w in marks {
        apply(&mut img, w)?;
    }
    crate::preview::encode_jpeg(&img, 88).context("encoding the preview")
}
