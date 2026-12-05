//! Text in pictures (G-X4): race bibs, signs and name cards, read once per photo and kept in
//! `.shotseer/text-in-photos.json` (a registered per-photo store, ADR 0020) so the search box finds
//! them by what they say ([`crate::collections::Query::words`]).
//!
//! Reading is behind [`Reader`]: Apple Vision's text recognition on macOS (built in,
//! `faces::vision::text_lines`), `Windows.Media.Ocr` on Windows (built in, `ocr_windows`, stream G2),
//! nothing on Linux (degrades: the store stays empty, the UI says there's no reader, and search
//! works on everything else, ADR 0001). Tests use a fake reader.
//!
//! Linux, researched (Nov 2026): the pure-Rust options are `ocrs` (MIT/Apache, ONNX-free `rten`
//! models, ~10 MB download, Latin script only, about as accurate as Tesseract on clean text but far
//! slower on 24 MP photos) and binding Tesseract (C++ library, not on every distribution). Neither
//! is worth a new component until a Linux build ships; `Reader` is where one would go.

use crate::photo_state::{Moves, PhotoStore, Travels};
use crate::relpath::RelPath;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const FILE: &str = "text-in-photos.json";

/// What was read in one photo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Read {
    /// The lines found, joined by newlines (empty: looked, found none).
    pub text: String,
    /// Which reader looked (a photo is read again only by a different one).
    pub engine: String,
}

type Map = BTreeMap<String, Read>;

fn path(lib: &Path) -> PathBuf {
    lib.join(crate::library::STATE_DIR).join(FILE)
}

fn load_map(lib: &Path) -> Map {
    std::fs::read(path(lib)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_map(lib: &Path, m: &Map) -> Result<()> {
    crate::photo_state::save(&path(lib), &serde_json::to_vec(m)?)
}

/// The text read in each photo that has any, by library-relative path.
pub fn load(lib: &Path) -> HashMap<String, String> {
    load_map(lib).into_iter().filter(|(_, r)| !r.text.trim().is_empty()).map(|(k, r)| (k, r.text)).collect()
}

/// Reads the text in a picture.
pub trait Reader: Sync {
    /// Short id kept with each result ("vision").
    fn id(&self) -> &str;
    /// The lines of text in the picture at `path` (None: couldn't look).
    fn read(&self, path: &Path) -> Option<Vec<String>>;
}

/// This computer's reader, if it has one: Apple Vision on macOS (`SHOTSEER_APPLE=0` turns it off),
/// Windows' own OCR where the user has a language for it. On Linux none: the store stays empty and
/// search works on everything else (ADR 0001).
pub fn reader() -> Option<Box<dyn Reader>> {
    #[cfg(target_os = "macos")]
    if crate::apple::enabled() && crate::faces::vision::available() {
        return Some(Box::new(Vision));
    }
    #[cfg(windows)]
    if crate::ocr_windows::available() {
        return Some(Box::new(WindowsOcr));
    }
    None
}

/// Which reader this computer has, for the UI: "Apple Vision", "Windows OCR", or None (said as
/// "no reader on this computer").
pub fn reader_name() -> Option<&'static str> {
    reader().map(|r| if r.id() == "vision" { "Apple Vision" } else { "Windows OCR" })
}

/// Windows' built-in text recognition (`Windows.Media.Ocr`).
#[cfg(windows)]
pub struct WindowsOcr;

#[cfg(windows)]
impl Reader for WindowsOcr {
    fn id(&self) -> &str {
        "windows-ocr"
    }
    fn read(&self, path: &Path) -> Option<Vec<String>> {
        let (img, o) = crate::preview::decode_unoriented(path, READ_AT, READ_AT)?;
        let img = crate::preview::orient(img, o);
        crate::ocr_windows::text_lines(&img).ok()
    }
}

/// The long side text is read at: bib numbers stay legible, a photo takes about 0.2 s.
pub const READ_AT: u32 = 2048;

/// Apple Vision's text recognition (built into macOS).
#[cfg(target_os = "macos")]
pub struct Vision;

#[cfg(target_os = "macos")]
impl Reader for Vision {
    fn id(&self) -> &str {
        "vision"
    }
    fn read(&self, path: &Path) -> Option<Vec<String>> {
        let (img, o) = crate::preview::decode_unoriented(path, READ_AT, READ_AT)?;
        let img = crate::preview::orient(img, o);
        crate::faces::vision::text_lines(&img).ok()
    }
}

/// Read the photos (library-relative paths) this reader hasn't looked at yet; saves as it goes
/// (every 50) and returns how many were read. `cancel` stops between photos.
pub fn index(lib: &Path, rels: &[String], reader: &dyn Reader, cancel: &dyn Fn() -> bool) -> Result<usize> {
    let mut m = load_map(lib);
    let todo: Vec<&String> = rels.iter().filter(|r| m.get(*r).is_none_or(|x| x.engine != reader.id())).collect();
    let mut n = 0;
    for chunk in todo.chunks(50) {
        if cancel() {
            break;
        }
        use rayon::prelude::*;
        let got: Vec<(String, Read)> = chunk
            .par_iter()
            .filter_map(|r| {
                let lines = reader.read(&lib.join(r.as_str()))?;
                Some(((*r).clone(), Read { text: lines.join("\n"), engine: reader.id().to_string() }))
            })
            .collect();
        n += got.len();
        m.extend(got);
        save_map(lib, &m)?;
    }
    Ok(n)
}

/// The per-photo store (ADR 0020): follows renames, forgotten with its photo; rebuilt from the
/// picture, so it never travels.
pub struct TextInPhotos;

impl PhotoStore for TextInPhotos {
    fn name(&self) -> &'static str {
        "text-in-photos"
    }
    fn entries(&self) -> &'static [&'static str] {
        &[FILE]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("read again from the picture where it lands")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        load_map(lib).keys().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let m = load_map(lib);
        let mut changed = false;
        let out: Map = m
            .into_iter()
            .map(|(k, v)| match moves.map_str(&k) {
                Some(n) => {
                    changed = true;
                    (n, v)
                }
                None => (k, v),
            })
            .collect();
        if changed { save_map(lib, &out) } else { Ok(()) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        let mut m = load_map(lib);
        let n = m.len();
        for r in rels {
            m.remove(r.as_str());
        }
        if m.len() != n { save_map(lib, &m) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Reader for Fake {
        fn id(&self) -> &str {
            "fake"
        }
        fn read(&self, path: &Path) -> Option<Vec<String>> {
            let name = path.file_name()?.to_string_lossy().to_string();
            Some(if name.starts_with("BIB") { vec!["RUNNER 1234".into(), "City Marathon".into()] } else { vec![] })
        }
    }

    /// `text` in Inter SemiBold (the watermark font), black on white, as a printed bib looks.
    #[cfg(target_os = "macos")]
    fn typed(text: &str, px: f32) -> image::RgbImage {
        use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
        let font = FontRef::try_from_slice(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")).unwrap();
        let f = font.as_scaled(PxScale::from(px));
        let width: f32 = text.chars().map(|c| f.h_advance(f.glyph_id(c))).sum();
        let (w, h) = (width as u32 + 2 * px as u32, (px * 2.0) as u32);
        let mut img = image::RgbImage::from_pixel(w, h, image::Rgb([255, 255, 255]));
        let mut x = px;
        for c in text.chars() {
            let g = f.glyph_id(c).with_scale_and_position(px, point(x, px * 1.4));
            x += f.h_advance(g.id);
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, cov| {
                    let (px_, py_) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                    if cov > 0.0 && px_ >= 0 && py_ >= 0 && (px_ as u32) < w && (py_ as u32) < h {
                        let v = (255.0 * (1.0 - cov.min(1.0))) as u8;
                        img.put_pixel(px_ as u32, py_ as u32, image::Rgb([v, v, v]));
                    }
                });
            }
        }
        img
    }

    /// The real reader on this Mac (Vision is built in: nothing downloaded). Skips, saying so, where
    /// Vision can't run (a stripped-down VM).
    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_a_bib_number() {
        if !crate::faces::vision::available() {
            eprintln!("skipped: Apple Vision isn't available here");
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("BIB.png");
        // Real glyphs, not the segment digits: a virtual Mac's Vision (CI) read those "4721" as "121H".
        typed("4721", 160.0).save(&p).unwrap();
        let lines = Vision.read(&p).expect("Vision looked");
        assert!(lines.iter().any(|l| l.replace(' ', "").contains("4721")), "read: {lines:?}");
    }

    #[test]
    fn text_is_read_once_kept_and_follows_its_photo() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".shotseer")).unwrap();
        let rels = vec!["2026/2026-11-08/BIB1.JPG".to_string(), "2026/2026-11-08/DSC1.JPG".to_string()];
        assert_eq!(index(d.path(), &rels, &Fake, &|| false).unwrap(), 2);
        assert_eq!(index(d.path(), &rels, &Fake, &|| false).unwrap(), 0, "read once per reader");
        let t = load(d.path());
        assert_eq!(t.len(), 1, "photos without text aren't listed");
        assert!(t["2026/2026-11-08/BIB1.JPG"].contains("1234"));
        let moves = Moves::folder(RelPath::parse("2026/2026-11-08").unwrap(), RelPath::parse("2026/2026-11-08 Marathon").unwrap());
        TextInPhotos.rekey(d.path(), &moves).unwrap();
        assert!(load(d.path()).contains_key("2026/2026-11-08 Marathon/BIB1.JPG"));
        TextInPhotos.forget(d.path(), &[RelPath::parse("2026/2026-11-08 Marathon/BIB1.JPG").unwrap()]).unwrap();
        assert!(load(d.path()).is_empty());
    }
}
