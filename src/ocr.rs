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

    /// Seven-segment digits, black on white, `scale` px per unit: something Vision can read without
    /// a font (the test images stay synthetic).
    #[cfg(target_os = "macos")]
    fn digits(text: &str, scale: u32) -> image::RgbImage {
        // Segments a–g as (x, y, w, h) in a 6×10 cell.
        const SEG: [(u32, u32, u32, u32); 7] =
            [(1, 0, 4, 1), (5, 1, 1, 4), (5, 5, 1, 4), (1, 9, 4, 1), (0, 5, 1, 4), (0, 1, 1, 4), (1, 4, 4, 1)];
        let on = |c: char| -> &'static [usize] {
            match c {
                '0' => &[0, 1, 2, 3, 4, 5],
                '1' => &[1, 2],
                '2' => &[0, 1, 6, 4, 3],
                '3' => &[0, 1, 6, 2, 3],
                '4' => &[5, 6, 1, 2],
                '5' => &[0, 5, 6, 2, 3],
                '6' => &[0, 5, 4, 3, 2, 6],
                '7' => &[0, 1, 2],
                '8' => &[0, 1, 2, 3, 4, 5, 6],
                _ => &[0, 1, 2, 3, 5, 6],
            }
        };
        let n = text.chars().count() as u32;
        let mut img = image::RgbImage::from_pixel((n * 9 + 6) * scale, 18 * scale, image::Rgb([255, 255, 255]));
        for (i, c) in text.chars().enumerate() {
            for &s in on(c) {
                let (x, y, w, h) = SEG[s];
                for py in (y + 4) * scale..(y + 4 + h) * scale {
                    for px in (i as u32 * 9 + 3 + x) * scale..(i as u32 * 9 + 3 + x + w) * scale {
                        img.put_pixel(px, py, image::Rgb([0, 0, 0]));
                    }
                }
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
        digits("4721", 12).save(&p).unwrap();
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
