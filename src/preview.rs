//! Fast previews: the image a camera (or DNG converter) embeds inside a RAW.
//!
//! * Sony ARW: a full-size JPEG in IFD0 (`JPEGInterchangeFormat`).
//! * DNG: reduced-resolution previews in SubIFDs, as JPEG or (DNG 1.7) JPEG XL,
//!   plus a small uncompressed RGB thumbnail in IFD0.
//!
//! Pulling those bytes out is far faster than decoding the RAW, so a card
//! of 25–40 MB RAWs can be shown almost instantly.

use crate::media::open_tiff;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum Preview {
    Jpeg(Vec<u8>),
    /// A JPEG XL codestream (DNG 1.7 previews).
    Jxl(Vec<u8>),
    /// Uncompressed 8-bit RGB (DNG IFD0 thumbnail).
    Rgb {
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
}

impl Preview {
    pub fn width_hint(&self) -> u32 {
        match self {
            Preview::Rgb { width, .. } => *width,
            _ => 0,
        }
    }
}

struct Cand {
    off: u64,
    len: u64,
    kind: u8, // 0 jpeg, 1 jxl, 2 rgb
    w: u32,
    h: u32,
    score: u64,
}

/// The best embedded preview: the smallest whose long edge is at least `want` px
/// (0 = the largest available).
pub fn embedded(path: &Path, want: u32) -> Option<Preview> {
    let own = own_embedded(path, want);
    let big = |p: &Option<Preview>| match p {
        Some(Preview::Jpeg(b)) => jpeg_size(b).map_or(0, |(w, h)| w.max(h)),
        Some(Preview::Rgb { width, height, .. }) => (*width).max(*height),
        Some(Preview::Jxl(_)) => u32::MAX,
        None => 0,
    };
    // A picture as large as asked (any, when nothing is asked) or a DNG (its own rule, `decode`): done.
    let have = big(&own);
    if have > 0 && (have >= want || want == 0) || crate::media::confirmed(path) == Some(crate::media::Format::Dng) {
        return own;
    }
    // Files whose previews Shotseer's TIFF walk doesn't find, or finds only a thumbnail of (Canon CR3, Fujifilm
    // RAF, Panasonic RW2's JpgFromRaw): LightCraft's craft-raw reads them, the whole file once.
    let bytes = std::fs::read(path).ok()?;
    let theirs = if want > 0 { craft_raw::embedded_jpeg_preview_covering(&bytes, want) } else { craft_raw::embedded_jpeg_preview(&bytes) };
    let theirs = theirs.filter(|b| !is_lossless_jpeg(b)).map(Preview::Jpeg);
    if big(&theirs) > have { theirs } else { own }
}

/// [`embedded`] through Shotseer's own TIFF walk: IFDs, SubIFDs and JPEGInterchangeFormat, a few reads.
fn own_embedded(path: &Path, want: u32) -> Option<Preview> {
    let (mut r, t) = open_tiff(path)?;
    let mut todo: Vec<u32> = vec![t.ifd0];
    let mut seen = std::collections::HashSet::new();
    let mut cands: Vec<Cand> = vec![];
    while let Some(off) = todo.pop() {
        if off == 0 || !seen.insert(off) || seen.len() > 16 {
            continue;
        }
        let (ifd, next) = t.ifd_with_next(&mut r, off);
        todo.push(next);
        let get = |tag: u16| ifd.iter().find(|e| e.tag == tag);
        if let Some(sub) = get(0x014A) {
            todo.extend(t.ints(&mut r, sub));
        }
        let w = get(0x0100).map(|e| t.int(e)).unwrap_or(0);
        let h = get(0x0101).map(|e| t.int(e)).unwrap_or(0);
        // JPEGInterchangeFormat / Length (ARW preview, EXIF thumbnails).
        if let (Some(o), Some(l)) = (get(0x0201), get(0x0202)) {
            cands.push(Cand { off: t.int(o) as u64, len: t.int(l) as u64, kind: 0, w: 0, h: 0, score: t.int(l) as u64 });
        }
        let reduced = get(0x00FE).is_some_and(|e| t.int(e) & 1 == 1);
        // Only rendered pictures (RGB / YCbCr): DNG 1.7 also stores reduced *raw* data
        // (Linear Raw, camera colour) that must never be shown as a preview.
        let rendered = get(0x0106).is_none_or(|e| matches!(t.int(e), 2 | 6));
        let comp = get(0x0103).map(|e| t.int(e)).unwrap_or(0);
        // One strip or one tile holding the whole image.
        let data = match (get(0x0111), get(0x0117), get(0x0144), get(0x0145)) {
            (Some(o), Some(l), _, _) if o.count == 1 => Some((t.int(o) as u64, t.int(l) as u64)),
            (_, _, Some(o), Some(l)) if o.count == 1 => Some((t.int(o) as u64, t.int(l) as u64)),
            _ => None,
        };
        if let (true, true, Some((o, l))) = (reduced, rendered, data) {
            let bps8 = get(0x0102).is_none_or(|e| e.count <= 4); // 8-bit, checked loosely
            let spp = get(0x0115).map(|e| t.int(e)).unwrap_or(1);
            match comp {
                6 | 7 => cands.push(Cand { off: o, len: l, kind: 0, w, h, score: (w as u64 * h as u64).max(l) }),
                52546 => cands.push(Cand { off: o, len: l, kind: 1, w, h, score: w as u64 * h as u64 }),
                1 if spp == 3 && bps8 && l == w as u64 * h as u64 * 3 => {
                    cands.push(Cand { off: o, len: l, kind: 2, w, h, score: w as u64 * h as u64 / 4 })
                }
                _ => {}
            }
        }
    }
    cands.retain(|c| c.len > 512 && c.len < 128 * 1024 * 1024);
    // JPEGInterchangeFormat doesn't say how big the picture is; read it from the JPEG header.
    for c in cands.iter_mut().filter(|c| c.kind == 0 && c.w == 0) {
        let mut head = vec![0u8; (c.len as usize).min(64 * 1024)];
        if r.seek(SeekFrom::Start(t.base + c.off)).is_ok()
            && r.read_exact(&mut head).is_ok()
            && let Some((w, h)) = jpeg_size(&head)
        {
            (c.w, c.h) = (w, h);
        }
    }
    // The smallest preview whose long edge covers `want` (fast to decode), else the largest.
    cands.sort_by_key(|c| std::cmp::Reverse(c.score));
    let long = |c: &Cand| c.w.max(c.h);
    let pick = if want > 0 { cands.iter().filter(|c| long(c) >= want).min_by_key(|c| long(c)).or(cands.first()) } else { cands.first() };
    let mut ordered: Vec<&Cand> = pick.into_iter().collect();
    ordered.extend(cands.iter().filter(|c| !pick.is_some_and(|p| std::ptr::eq(*c, p))));
    for c in ordered {
        let mut buf = vec![0u8; c.len as usize];
        if r.seek(SeekFrom::Start(t.base + c.off)).is_err() || r.read_exact(&mut buf).is_err() {
            continue;
        }
        match c.kind {
            0 if buf.starts_with(&[0xFF, 0xD8]) && !is_lossless_jpeg(&buf) => return Some(Preview::Jpeg(buf)),
            1 => return Some(Preview::Jxl(buf)),
            2 => return Some(Preview::Rgb { width: c.w, height: c.h, data: buf }),
            _ => {}
        }
    }
    None
}

/// Back-compat helper: the largest embedded JPEG only.
pub fn embedded_jpeg(path: &Path) -> Option<Vec<u8>> {
    match embedded(path, 0)? {
        Preview::Jpeg(b) => Some(b),
        _ => None,
    }
}

/// Width and height from a JPEG's SOF marker.
pub fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if matches!(m, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return Some((w, h));
        }
        if m == 0xDA {
            return None;
        }
        i += 2 + u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
    }
    None
}

/// SOF3 = lossless JPEG (raw sensor data, not a viewable preview).
fn is_lossless_jpeg(b: &[u8]) -> bool {
    let mut i = 2;
    while i + 4 < b.len() && i < 65536 {
        if b[i] != 0xFF {
            return false;
        }
        let m = b[i + 1];
        if m == 0xC3 {
            return true;
        }
        if (0xC0..=0xC2).contains(&m) || m == 0xDA {
            return false;
        }
        i += 2 + u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
    }
    false
}

/// Sony cards keep a small JPEG per clip in `M4ROOT/THMBNL/<clip>T01.JPG`.
pub fn sony_clip_thumbnail(video: &Path) -> Option<PathBuf> {
    let stem = video.file_stem()?.to_string_lossy().to_string();
    let m4root = video.parent()?.parent()?; // …/M4ROOT/CLIP/C0001.MP4
    ["T01.JPG", "T01.jpg"].iter().map(|s| m4root.join("THMBNL").join(format!("{stem}{s}"))).find(|p| p.is_file())
}

// ---------- decoding (shared by the app's thumbnails, culling and export) ----------

use crate::media::{Kind, read_meta};
use image::{DynamicImage, RgbImage, imageops};

/// Decode any photo or clip thumbnail to an upright RGB image no larger than `max` px on its long edge.
/// RAWs use the smallest embedded preview that covers `max`; JPEGs decode with DCT scaling, so this stays fast.
pub fn decode(path: &Path, max: u32) -> Option<RgbImage> {
    decode_from(path, max, max)
}

/// Like [`decode`], but a RAW's preview must be at least `source` px on its long edge
/// (u32::MAX = always the full-size one, e.g. when judging sharpness).
///
/// A decoder that panics on a damaged file (ours or a dependency's) gives `None`, so indexing,
/// culling, develop and the CLI carry on with the next file instead of going down with this one.
pub fn decode_from(path: &Path, max: u32, source: u32) -> Option<RgbImage> {
    decode_unoriented(path, max, source).map(|(img, o)| orient(img, o))
}

/// A photo at the first JPEG DCT scale (1/8, 1/4, 1/2, 1) whose long edge is at least `min` px,
/// not resized further (a 7008 px Sony preview asked for 1024 comes back at 1752): what
/// [`decode_from`] decodes on the way, for analyses that can use the extra pixels.
pub fn decode_at_least(path: &Path, min: u32) -> Option<RgbImage> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_unguarded(path, min, u32::MAX, false)))
        .unwrap_or(None)
        .map(|(img, o)| orient(img, o))
}

/// Like [`decode_from`], but as the sensor recorded it: the picture before its EXIF orientation is
/// applied, and that orientation (1…8). Sensor dust sits at fixed positions in this frame.
pub fn decode_unoriented(path: &Path, max: u32, source: u32) -> Option<(RgbImage, u16)> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_unguarded(path, max, source, true))).unwrap_or(None)
}

fn decode_unguarded(path: &Path, max: u32, source: u32, fit_to_max: bool) -> Option<(RgbImage, u16)> {
    let fit = |img: RgbImage, max: u32| if fit_to_max { fit(img, max) } else { img };
    // By content: a JPEG named .ARW decodes as the JPEG it is.
    let kind = crate::media::confirmed(path)?.kind();
    let (img, orientation) = match kind {
        Kind::Xmp => return None,
        Kind::Video | Kind::Sidecar => {
            // The clip's own first frame; the camera's card thumbnail only when ffmpeg is missing.
            let vid = if kind == Kind::Sidecar { video_for_sidecar(path) } else { Some(path.to_path_buf()) };
            // stream MAC: AVFoundation first on a Mac (hardware decode, no ffmpeg needed), then ffmpeg.
            #[cfg(target_os = "macos")]
            if let Some(img) = vid.as_deref().and_then(|v| crate::apple::avframe::first_frame(v, max)) {
                return Some((fit(img, max), 1));
            }
            if let Some(img) = vid.and_then(|v| crate::video::frame(&v, max)) {
                return Some((fit(img, max), 1));
            }
            let th = sony_clip_thumbnail(path).or_else(|| library_video_thumb(path))?;
            (decode_jpeg(&std::fs::read(th).ok()?, max)?, 1)
        }
        Kind::Raw => {
            let o = read_meta(path).map(|m| m.orientation).unwrap_or(1);
            let dng = crate::media::confirmed(path) == Some(crate::media::Format::Dng);
            let pre = embedded(path, source);
            // A DNG whose previews are too small (DNG Converter often keeps only a 256 px
            // thumbnail): develop the raw data instead of blowing the thumbnail up.
            let small = match &pre {
                None => true,
                Some(Preview::Rgb { width, height, .. }) => (*width).max(*height) < max.min(source).min(2048) * 9 / 10,
                Some(Preview::Jpeg(b)) => jpeg_size(b).is_some_and(|(w, h)| w.max(h) < max.min(source).min(2048) * 9 / 10),
                Some(Preview::Jxl(_)) => false,
            };
            if dng
                && small
                && let Some(img) = crate::dng::develop(path, max)
            {
                return Some((img, o));
            }
            let img = match pre? {
                Preview::Jpeg(b) => decode_jpeg(&b, max)?,
                Preview::Jxl(b) => {
                    let dec = jxl_oxide::integration::JxlDecoder::new(std::io::Cursor::new(b)).ok()?;
                    let (w, h) = image::ImageDecoder::dimensions(&dec);
                    if (w as u64) * (h as u64) > 200_000_000 {
                        return None;
                    }
                    DynamicImage::from_decoder(dec).ok()?.to_rgb8()
                }
                Preview::Rgb { width, height, data } => RgbImage::from_raw(width, height, data)?,
            };
            (img, o)
        }
        // HEIF / HEIC / HIF are HEVC inside: `craft-heif` on every OS (upright, HDR files as their SDR
        // picture), ImageIO on a Mac for what it refuses.
        Kind::Jpeg if is_heif(path) => {
            if let Some(h) = crate::heif::decode(path, max) {
                (h.image, 1)
            } else {
                #[cfg(target_os = "macos")]
                let decoded = crate::apple::imageio::decode(path, max);
                #[cfg(not(target_os = "macos"))]
                let decoded: Option<(RgbImage, u16)> = None;
                decoded?
            }
        }
        Kind::Jpeg => {
            let o = read_meta(path).map(|m| m.orientation).unwrap_or(1);
            (decode_jpeg(&std::fs::read(path).ok()?, max)?, o)
        }
        Kind::Rendered => {
            let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.to_rgb8();
            (img, read_meta(path).map(|m| m.orientation).unwrap_or(1))
        }
    };
    Some((fit(img, max), orientation))
}

/// HEIF family (HEVC-coded stills: iPhone HEIC, Sony HIF).
pub fn is_heif(path: &Path) -> bool {
    crate::media::confirmed(path) == Some(crate::media::Format::Heif)
}

/// Why this computer can't show `path`, in a plain sentence, or None when it can (or should). Asked
/// only after decoding failed: a HEIF `craft-heif` doesn't read (an image sequence, an overlay…) and,
/// on a Mac, ImageIO didn't either.
pub fn undecodable(path: &Path) -> Option<&'static str> {
    if !is_heif(path) {
        return None;
    }
    #[cfg(target_os = "macos")]
    if crate::apple::enabled() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    matches!(craft_heif::probe(&bytes), Err(craft_heif::Error::Unsupported(_)))
        .then_some("Shotseer can't show this kind of HEIF photo yet. It's imported and kept; open it in another app.")
}

/// `C0001M01.XML` → `C0001.MP4` beside it.
fn video_for_sidecar(xml: &Path) -> Option<PathBuf> {
    let stem = xml.file_stem()?.to_string_lossy();
    let base = stem.get(..stem.len().checked_sub(3)?)?;
    ["MP4", "mp4", "MOV", "mov"].iter().map(|e| xml.with_file_name(format!("{base}.{e}"))).find(|p| p.is_file())
}

/// Clips copied into a library carry their card thumbnail in `.shotseer/thumbs`.
fn library_video_thumb(video: &Path) -> Option<PathBuf> {
    video
        .ancestors()
        .skip(1)
        .find(|a| a.join(crate::library::STATE_DIR).is_dir())
        .map(|root| crate::library::Library::thumb_path(root, video))
        .filter(|p| p.is_file())
}

/// Decode a JPEG using DCT scaling (1/2, 1/4, 1/8) so a 33 MP file decodes in milliseconds.
pub fn decode_jpeg(bytes: &[u8], w: u32) -> Option<RgbImage> {
    let mut d = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    d.read_info().ok()?;
    // A damaged header can claim a 65535² image; real previews are far smaller.
    let i = d.info()?;
    if (i.width as u64) * (i.height as u64) > 200_000_000 {
        return None;
    }
    let t = w.min(u16::MAX as u32) as u16;
    let (sw, sh) = d.scale(t, t).ok()?;
    let px = d.decode().ok()?;
    let info = d.info()?;
    let (sw, sh) = (sw as u32, sh as u32);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => RgbImage::from_raw(sw, sh, px),
        jpeg_decoder::PixelFormat::L8 => Some(DynamicImage::ImageLuma8(image::GrayImage::from_raw(sw, sh, px)?).to_rgb8()),
        jpeg_decoder::PixelFormat::CMYK32 => {
            let rgb = px
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| {
                    let k = 255 - c[3] as u32;
                    [c[0], c[1], c[2]].map(|v| ((255 - v as u32) * k / 255) as u8)
                })
                .collect();
            RgbImage::from_raw(sw, sh, rgb)
        }
        _ => None,
    }
}

/// An 8-bit image of any layout the render's steps handle (RGB pictures, one-channel planes): each
/// step ([`fit`], [`resize`], [`orient`], `develop::geometry`, `lens::correct`) has one
/// implementation for all of them.
pub trait Px: image::Pixel<Subpixel = u8> + Send + Sync + 'static {
    /// The image as RGB, for the steps that only light has (dust): None for other layouts.
    fn as_rgb_mut(_: &mut Buf<Self>) -> Option<&mut RgbImage> {
        None
    }
}
impl Px for image::Rgb<u8> {
    fn as_rgb_mut(img: &mut RgbImage) -> Option<&mut RgbImage> {
        Some(img)
    }
}
impl Px for image::Luma<u8> {}

/// What a layer of a render holds, for the steps that treat light differently from other values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// The picture: sRGB colour. Vignetting is corrected in its linear light; dust is taken out of it.
    Light,
    /// A ratio between two renditions (the HDR gain plane): moved with the picture, never brightened.
    Ratio,
}

/// An image of a [`Px`] layout.
pub type Buf<P> = image::ImageBuffer<P, Vec<u8>>;

/// At most `w` px on the long edge, area-averaged (like `imageops::thumbnail`, SIMD).
pub fn fit<P: Px>(img: Buf<P>, w: u32) -> Buf<P>
where
    Buf<P>: fast_image_resize::IntoImageView + fast_image_resize::IntoImageViewMut,
{
    let (iw, ih) = img.dimensions();
    let long = iw.max(ih);
    if long <= w {
        return img;
    }
    let s = w as f32 / long as f32;
    resize(&img, ((iw as f32 * s).round() as u32).max(1), ((ih as f32 * s).round() as u32).max(1), fast_image_resize::FilterType::Box)
}

/// Resize with SIMD convolution (several times faster than `imageops`).
pub fn resize<P: Px>(img: &Buf<P>, w: u32, h: u32, filter: fast_image_resize::FilterType) -> Buf<P>
where
    Buf<P>: fast_image_resize::IntoImageView + fast_image_resize::IntoImageViewMut,
{
    use fast_image_resize::{ResizeAlg, ResizeOptions, Resizer};
    let mut dst = Buf::<P>::new(w, h);
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
    match Resizer::new().resize(img, &mut dst, &opts) {
        Ok(()) => dst,
        Err(_) => imageops::resize(img, w, h, imageops::FilterType::Triangle),
    }
}

/// Turned upright from EXIF orientation `o`.
pub fn orient<P: Px>(img: Buf<P>, o: u16) -> Buf<P> {
    match o {
        2 => imageops::flip_horizontal(&img),
        3 => imageops::rotate180(&img),
        4 => imageops::flip_vertical(&img),
        5 => imageops::flip_horizontal(&imageops::rotate90(&img)),
        6 => imageops::rotate90(&img),
        7 => imageops::flip_horizontal(&imageops::rotate270(&img)),
        8 => imageops::rotate270(&img),
        _ => img,
    }
}

/// The EXIF orientation that shows a photo stored with orientation `o` turned `quarter` times a
/// quarter clockwise (the edit's 90° rotation): every render path, spot mapping included, then takes the
/// turned photo as if the camera had written that orientation. Each orientation is a rotation (clockwise
/// quarters, `rotate90` first) followed by an optional horizontal flip; turning a flipped one turns it the
/// other way under the flip. Mirrored in `src/develop/gpu` (the Edit view's shaders) (`turn`).
pub fn turn(o: u16, quarter: u8) -> u16 {
    const CODES: [(u8, bool); 8] = [(0, false), (0, true), (2, false), (2, true), (1, true), (1, false), (3, true), (3, false)];
    let (r, f) = CODES[usize::from(o.clamp(1, 8) - 1)];
    let q = quarter % 4;
    let r = if f { (r + 4 - q) % 4 } else { (r + q) % 4 };
    CODES.iter().position(|&c| c == (r, f)).map_or(1, |i| i as u16 + 1)
}

/// Encode RGB as JPEG (SIMD encoder; ~3× faster than `image`'s).
pub fn encode_jpeg(img: &RgbImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(img.as_raw().len() / 8);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    enc.encode(img.as_raw(), u16::try_from(img.width()).ok()?, u16::try_from(img.height()).ok()?, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(out)
}

/// Encode RGB as PNG, lossless, compressed fast: for a picture that is edited further, where JPEG's
/// blocks would be lifted into sight (the Edit view's source: its colour-keyed sliders, Skin
/// luminance on a dark silhouette, turned the 8×8 colour blocks into luminance blocks).
pub fn encode_png(img: &RgbImage) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::with_capacity(img.as_raw().len() / 2);
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod png_tests {
    /// The Edit view's source keeps every pixel: a dark, low-colour picture (a silhouette's skin, where
    /// JPEG's 8×8 colour blocks became luminance blocks under Skin luminance) comes back exactly.
    #[test]
    fn the_edit_views_source_is_lossless() {
        let img = image::RgbImage::from_fn(97, 61, |x, y| {
            let n = (x * 7 + y * 13) % 5;
            image::Rgb([(14 + n) as u8, (10 + (x % 3)) as u8, (8 + (y % 2)) as u8])
        });
        let png = super::encode_png(&img).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let back = image::load_from_memory(&png).unwrap().to_rgb8();
        assert_eq!(back.as_raw(), img.as_raw());
    }
}

#[cfg(test)]
mod turn_tests {
    /// `turn` agrees with the pixels: orienting by `turn(o, q)` is orienting by `o` then turning q
    /// quarters clockwise, for every orientation and quarter.
    #[test]
    fn turning_an_orientation_matches_rotating_its_pixels() {
        let img = image::RgbImage::from_fn(3, 2, |x, y| image::Rgb([(x * 40) as u8, (y * 90) as u8, (x + 3 * y) as u8]));
        for o in 1..=8u16 {
            let mut want = super::orient(img.clone(), o);
            for q in 0..4u8 {
                assert_eq!(super::orient(img.clone(), super::turn(o, q)), want, "orientation {o}, {q} quarter(s)");
                want = image::imageops::rotate90(&want);
            }
        }
    }
}
