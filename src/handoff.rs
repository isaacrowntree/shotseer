//! Picked clips handed to an editor (J11-02): copied into a folder the editor imports from, each with
//! the files that carry its marks and metadata (`<clip>.xmp`, J11-01; Sony's `<clip>M01.XML`), or
//! shown in Finder / Explorer for dragging. Timelines are the editor's (or focalcut's), not ours.
//!
//! A copy lands as `.part`, is flushed and checked by size, then renamed; a file already there with
//! the same size counts as copied before, and one with another size is never overwritten.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// What [`copy_to`] did.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, specta::Type)]
pub struct ClipsCopied {
    /// Clips copied now, and clips already in the folder (same name and size).
    pub copied: u32,
    pub already: u32,
    /// Bytes written (f64 on the wire).
    pub bytes: f64,
    /// Files that couldn't be copied: (file name, why).
    pub errors: Vec<(String, String)>,
}

/// The files that travel with a clip: its XMP sidecar and Sony's XML (same folder, same stem).
pub fn companions(clip: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (clip.parent(), clip.file_stem().map(|s| s.to_string_lossy().to_string())) else { return vec![] };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else { return false };
            let lower = name.to_lowercase();
            let (stem, lstem) = (stem.as_str(), stem.to_lowercase());
            p != clip
                && (lower == format!("{lstem}.xmp")
                    || name
                        .strip_prefix(stem)
                        .is_some_and(|rest| rest.len() == 7 && rest.starts_with('M') && rest.to_lowercase().ends_with(".xml")))
        })
        .collect();
    out.sort();
    out
}

/// One file into `dest`: true if written, false if the same file (by size) was there already.
fn copy_one(src: &Path, dest: &Path) -> Result<bool> {
    let name = src.file_name().context("no file name")?;
    let to = dest.join(name);
    let size = std::fs::metadata(src).with_context(|| format!("can't read {}", src.display()))?.len();
    if let Ok(m) = std::fs::metadata(&to) {
        anyhow::ensure!(m.len() == size, "a different file called {} is already in that folder", name.to_string_lossy());
        return Ok(false);
    }
    let part = dest.join(format!(".{}.part", name.to_string_lossy()));
    let r = (|| -> Result<()> {
        let mut from = std::fs::File::open(src)?;
        let mut out = std::fs::File::create(&part)?;
        std::io::copy(&mut from, &mut out)?;
        out.sync_all()?;
        let got = std::fs::metadata(&part)?.len();
        anyhow::ensure!(got == size, "copied {got} of {size} bytes");
        std::fs::rename(&part, &to)?;
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r.map(|_| true)
}

/// Copy `clips` (and their [`companions`]) into `dest`, which must exist. Nothing is moved or changed
/// in the library.
pub fn copy_to(clips: &[PathBuf], dest: &Path) -> Result<ClipsCopied> {
    anyhow::ensure!(dest.is_dir(), "{} isn't a folder that exists", dest.display());
    let mut c = ClipsCopied::default();
    for clip in clips {
        let name = clip.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match copy_one(clip, dest) {
            Ok(true) => {
                c.copied += 1;
                c.bytes += std::fs::metadata(clip).map(|m| m.len()).unwrap_or(0) as f64;
            }
            Ok(false) => c.already += 1,
            Err(e) => {
                c.errors.push((name, format!("{e:#}")));
                continue;
            }
        }
        for side in companions(clip) {
            // A sidecar changes as marks change: the newest one always goes.
            let to = dest.join(side.file_name().unwrap_or_default());
            let _ = std::fs::remove_file(&to);
            if let Err(e) = copy_one(&side, dest) {
                c.errors.push((side.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), format!("{e:#}")));
            }
        }
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_clips_go_with_their_sidecars_and_nothing_is_overwritten() {
        let t = tempfile::tempdir().unwrap();
        let day = t.path().join("day");
        let out = t.path().join("for-the-editor");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for (n, b) in [
            ("C0001.MP4", &b"clip one"[..]),
            ("C0001.xmp", b"<x/>"),
            ("C0001M01.XML", b"<sony/>"),
            ("C0002.MP4", b"clip two!"),
            ("C0010.MP4", b"x"),
        ] {
            std::fs::write(day.join(n), b).unwrap();
        }
        assert_eq!(companions(&day.join("C0001.MP4")), [day.join("C0001.xmp"), day.join("C0001M01.XML")]);
        assert!(companions(&day.join("C0002.MP4")).is_empty(), "C0010 isn't C0001's (or C0002's)");
        let clips = [day.join("C0001.MP4"), day.join("C0002.MP4")];
        let c = copy_to(&clips, &out).unwrap();
        assert_eq!((c.copied, c.already, c.bytes), (2, 0, 17.0));
        assert!(c.errors.is_empty(), "{c:?}");
        let mut names: Vec<String> =
            std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        names.sort();
        assert_eq!(names, ["C0001.MP4", "C0001.xmp", "C0001M01.XML", "C0002.MP4"], "no .part left behind");
        // Again, after a new mark: the clips are there already, the sidecar is the new one.
        std::fs::write(day.join("C0001.xmp"), b"<x pick='1'/>").unwrap();
        let c = copy_to(&clips, &out).unwrap();
        assert_eq!((c.copied, c.already), (0, 2));
        assert_eq!(std::fs::read(out.join("C0001.xmp")).unwrap(), b"<x pick='1'/>");
        // A different file of the same name is never overwritten.
        std::fs::write(out.join("C0002.MP4"), b"someone else's").unwrap();
        let c = copy_to(&clips[1..], &out).unwrap();
        assert_eq!(c.errors.len(), 1, "{c:?}");
        assert_eq!(std::fs::read(out.join("C0002.MP4")).unwrap(), b"someone else's");
        assert!(copy_to(&clips, &t.path().join("missing")).is_err());
        // The library's files are untouched.
        assert_eq!(std::fs::read(day.join("C0001.MP4")).unwrap(), b"clip one");
    }
}
