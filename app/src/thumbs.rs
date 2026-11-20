//! `thumb://` protocol: small, oriented, cached JPEG thumbnails for any
//! photo or clip, served from a bounded worker pool so a big grid doesn't
//! hammer the card reader with hundreds of parallel reads.
//!
//! URL: thumb://localhost/<percent-encoded absolute path>?w=<max px>

use image::{DynamicImage, RgbImage, imageops};
use percent_encoding::percent_decode_str;
use siftshot::library::{Library, STATE_DIR};
use siftshot::media::{Kind, classify, read_meta};
use siftshot::preview::{Preview, embedded, sony_clip_thumbnail};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use tauri::UriSchemeResponder;
use tauri::http::{Request, Response};

type Job = (Request<Vec<u8>>, UriSchemeResponder);

pub struct Pool {
    tx: Mutex<Sender<Job>>,
}

impl Pool {
    pub fn new() -> Self {
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        for _ in 0..n {
            let rx = rx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = rx.lock().unwrap().recv();
                    let Ok((req, resp)) = job else { break };
                    resp.respond(handle(&req));
                }
            });
        }
        Pool { tx: Mutex::new(tx) }
    }

    pub fn serve(&self, req: Request<Vec<u8>>, resp: UriSchemeResponder) {
        let _ = self.tx.lock().unwrap().send((req, resp));
    }
}

fn handle(req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let uri = req.uri();
    let raw = uri.path().trim_start_matches('/');
    let path = PathBuf::from(percent_decode_str(raw).decode_utf8_lossy().into_owned());
    let w: u32 = uri
        .query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("w=")))
        .and_then(|v| v.parse().ok())
        .unwrap_or(480)
        .clamp(64, 4096);
    match thumbnail(&path, w) {
        Some(bytes) => Response::builder()
            .header("Content-Type", "image/jpeg")
            .header("Cache-Control", "max-age=31536000, immutable")
            .header("Access-Control-Allow-Origin", "*")
            .body(bytes)
            .unwrap(),
        None => Response::builder().status(404).header("Access-Control-Allow-Origin", "*").body(vec![]).unwrap(),
    }
}

fn cache_file(path: &Path, w: u32) -> Option<PathBuf> {
    let md = std::fs::metadata(path).ok()?;
    let mt = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let key = blake3::hash(format!("v2|{}|{}|{}|{}", path.display(), md.len(), mt, w).as_bytes()).to_hex();
    Some(dirs::cache_dir()?.join("siftshot").join("thumbs").join(&key[..2]).join(format!("{}.jpg", &key[..32])))
}

pub fn thumbnail(path: &Path, w: u32) -> Option<Vec<u8>> {
    let cache = cache_file(path, w);
    if let Some(c) = &cache {
        if let Ok(b) = std::fs::read(c) {
            return Some(b);
        }
    }
    let img = render(path, w)?;
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&img).ok()?;
    if let Some(c) = cache {
        let _ = std::fs::create_dir_all(c.parent().unwrap());
        let _ = std::fs::write(c, &out);
    }
    Some(out)
}

fn render(path: &Path, w: u32) -> Option<RgbImage> {
    let kind = classify(path)?;
    let (img, orientation) = match kind {
        Kind::Xmp => return None,
        Kind::Video | Kind::Sidecar => {
            let th = sony_clip_thumbnail(path).or_else(|| library_video_thumb(path))?;
            (decode_jpeg(&std::fs::read(th).ok()?, w)?, 1)
        }
        Kind::Raw => {
            let o = read_meta(path).map(|m| m.orientation).unwrap_or(1);
            let img = match embedded(path, w.max(1024))? {
                Preview::Jpeg(b) => decode_jpeg(&b, w)?,
                Preview::Jxl(b) => {
                    let dec = jxl_oxide::integration::JxlDecoder::new(std::io::Cursor::new(b)).ok()?;
                    DynamicImage::from_decoder(dec).ok()?.to_rgb8()
                }
                Preview::Rgb { width, height, data } => RgbImage::from_raw(width, height, data)?,
            };
            (img, o)
        }
        Kind::Jpeg => {
            let o = read_meta(path).map(|m| m.orientation).unwrap_or(1);
            (decode_jpeg(&std::fs::read(path).ok()?, w)?, o)
        }
        Kind::Rendered => {
            let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.to_rgb8();
            (img, read_meta(path).map(|m| m.orientation).unwrap_or(1))
        }
    };
    let img = fit(img, w);
    Some(orient(img, orientation))
}

/// Clips copied into a library carry their card thumbnail in `.siftshot/thumbs`.
fn library_video_thumb(video: &Path) -> Option<PathBuf> {
    video.ancestors().skip(1).find(|a| a.join(STATE_DIR).is_dir()).map(|root| Library::thumb_path(root, video)).filter(|p| p.is_file())
}

/// Decode a JPEG using DCT scaling (1/2, 1/4, 1/8) so a 33 MP file decodes in milliseconds.
fn decode_jpeg(bytes: &[u8], w: u32) -> Option<RgbImage> {
    let mut d = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    d.read_info().ok()?;
    let t = w.min(u16::MAX as u32) as u16;
    let (sw, sh) = d.scale(t, t).ok()?;
    let px = d.decode().ok()?;
    let info = d.info()?;
    let (sw, sh) = (sw as u32, sh as u32);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => RgbImage::from_raw(sw, sh, px),
        jpeg_decoder::PixelFormat::L8 => {
            Some(DynamicImage::ImageLuma8(image::GrayImage::from_raw(sw, sh, px)?).to_rgb8())
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            let rgb = px
                .chunks_exact(4)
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

fn fit(img: RgbImage, w: u32) -> RgbImage {
    let (iw, ih) = img.dimensions();
    let long = iw.max(ih);
    if long <= w {
        return img;
    }
    let s = w as f32 / long as f32;
    imageops::thumbnail(&img, ((iw as f32 * s).round() as u32).max(1), ((ih as f32 * s).round() as u32).max(1))
}

fn orient(img: RgbImage, o: u16) -> RgbImage {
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
