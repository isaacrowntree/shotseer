//! The one way Siftshot deletes a photo (J9-05): to the OS Trash / Recycle Bin, never for good,
//! from an explicit button with a confirm (never a key, ui-decisions D4). Every batch is logged in
//! `<library>/.siftshot/trash-<time>.tsv` (`original<TAB>where it went in the Trash`), so Put Back
//! works from the app: macOS moves the file back from where NSFileManager put it; Windows and
//! Linux restore it through the Recycle Bin / freedesktop Trash. The photo's records (flags,
//! stars, keywords, edits) are kept, so a file put back has them again.

use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Send one file to the Trash. Returns where it went, when the OS says (macOS).
pub fn send(file: &Path) -> Result<Option<PathBuf>> {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSFileManager, NSURL};
        let url = NSURL::from_file_path(file).context("not a file path")?;
        let mut out = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut out))
            .map_err(|e| anyhow::anyhow!("{}", e.localizedDescription()))?;
        Ok(out.and_then(|u| u.to_file_path()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        trash::delete(file).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(None)
    }
}

/// Put files back from the Trash to where they were. `entries`: (original, where it went).
fn restore(entries: &[(PathBuf, Option<PathBuf>)]) -> Vec<(PathBuf, String)> {
    let mut errors = vec![];
    #[cfg(target_os = "macos")]
    for (orig, trashed) in entries {
        let r = (|| -> Result<()> {
            let t = trashed.as_ref().context("the Trash didn't say where it put it")?;
            if orig.exists() {
                bail!("a file is there again; both kept (the other is still in the Trash)");
            }
            if !t.exists() {
                bail!("it isn't in the Trash any more (emptied?)");
            }
            if let Some(d) = orig.parent() {
                std::fs::create_dir_all(d)?;
            }
            crate::merge::move_file(t, orig, true)
        })();
        if let Err(e) = r {
            errors.push((orig.clone(), format!("{e:#}")));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let wanted: std::collections::HashSet<&PathBuf> = entries.iter().map(|(o, _)| o).collect();
        match trash::os_limited::list() {
            Ok(items) => {
                // The newest trashing of each path, if the same name was trashed more than once.
                let mut pick: std::collections::HashMap<PathBuf, trash::TrashItem> = std::collections::HashMap::new();
                for it in items {
                    let o = it.original_path();
                    if wanted.contains(&o) && pick.get(&o).is_none_or(|p| p.time_deleted < it.time_deleted) {
                        pick.insert(o, it);
                    }
                }
                for (o, _) in entries {
                    if !pick.contains_key(o) {
                        errors.push((o.clone(), "it isn't in the Recycle Bin / Trash any more (emptied?)".into()));
                    } else if o.exists() {
                        pick.remove(o);
                        errors.push((o.clone(), "a file is there again; both kept (the other is still in the Trash)".into()));
                    }
                }
                if let Err(e) = trash::os_limited::restore_all(pick.into_values()) {
                    errors.push((PathBuf::new(), format!("{e}")));
                }
            }
            Err(e) => errors.push((PathBuf::new(), format!("can't read the Recycle Bin / Trash: {e}"))),
        }
    }
    errors
}

/// What a batch sent to the Trash.
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct Trashed {
    pub shots: usize,
    pub files: usize,
    pub bytes: u64,
    pub errors: Vec<(String, String)>,
    /// The batch's log, for Put Back (`None` when nothing went).
    pub log: Option<String>,
}

/// The files of the shots flagged Reject in a library day (its segments included): each shot's
/// RAW, JPEG and sidecars. Reads only.
pub fn rejects_in(day: &Path) -> (usize, Vec<PathBuf>, u64) {
    let shots = crate::browse::shots_in(day);
    let mut files: Vec<PathBuf> = vec![];
    let mut n = 0;
    for s in shots.iter().filter(|s| s.flag.as_deref() == Some("reject")) {
        n += 1;
        for f in &s.files {
            let p = PathBuf::from(&f.path);
            if let Some(stem) = p.file_stem() {
                let xmp = p.with_file_name(format!("{}.xmp", stem.to_string_lossy()));
                if xmp.is_file() && !files.contains(&xmp) {
                    files.push(xmp);
                }
            }
            if !files.contains(&p) {
                files.push(p);
            }
        }
    }
    let bytes = files.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
    (n, files, bytes)
}

/// Send these files (all inside `library`) to the Trash and log the batch for Put Back.
pub fn send_all(library: &Path, files: &[PathBuf], shots: usize) -> Result<Trashed> {
    for f in files {
        if !f.starts_with(library) {
            bail!("{} isn't in the library {}", f.display(), library.display());
        }
    }
    let dir = library.join(crate::library::STATE_DIR);
    std::fs::create_dir_all(&dir)?;
    let log = dir.join(format!("trash-{}.tsv", chrono::Local::now().format("%Y%m%d-%H%M%S%.3f")));
    let mut w = std::io::BufWriter::new(std::fs::File::create(&log)?);
    writeln!(w, "# trash\t{}", library.display())?;
    let mut out = Trashed { shots, ..Default::default() };
    for f in files {
        let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
        match send(f) {
            Ok(to) => {
                out.files += 1;
                out.bytes += size;
                writeln!(w, "{}\t{}", f.display(), to.map(|t| t.display().to_string()).unwrap_or_default())?;
                w.flush()?; // each line as it happens: Put Back works after a crash too
            }
            Err(e) => out.errors.push((f.display().to_string(), format!("{e:#}"))),
        }
    }
    drop(w);
    if out.files == 0 {
        let _ = std::fs::remove_file(&log);
    } else {
        out.log = Some(log.display().to_string());
    }
    Ok(out)
}

/// Put a batch back from the Trash (from its log). Returns how many came back, and the failures.
pub fn put_back(log: &Path) -> Result<(usize, Vec<(String, String)>)> {
    let text = std::fs::read_to_string(log).with_context(|| format!("reading {}", log.display()))?;
    if text.lines().any(|l| l.starts_with("# put back\t")) {
        bail!("These were already put back.");
    }
    let entries: Vec<(PathBuf, Option<PathBuf>)> = text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(o, t)| (PathBuf::from(o), (!t.is_empty()).then(|| PathBuf::from(t))))
        .collect();
    let errors = restore(&entries);
    let failed: std::collections::HashSet<&PathBuf> = errors.iter().map(|(p, _)| p).collect();
    let n = if failed.contains(&PathBuf::new()) { 0 } else { entries.iter().filter(|(o, _)| !failed.contains(o) && o.exists()).count() };
    let mut f = std::fs::OpenOptions::new().append(true).open(log)?;
    writeln!(f, "# put back\t{}\t{n}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"))?;
    Ok((n, errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the explicit route exists: the library check refuses anything outside it, and nothing
    /// is sent when the list is empty (no OS Trash is touched by this test).
    #[test]
    fn refuses_files_outside_the_library() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        std::fs::create_dir_all(&lib).unwrap();
        let outside = t.path().join("elsewhere.ARW");
        std::fs::write(&outside, b"x").unwrap();
        assert!(send_all(&lib, std::slice::from_ref(&outside), 1).is_err());
        assert!(outside.exists());
        let none = send_all(&lib, &[], 0).unwrap();
        assert!(none.log.is_none() && none.files == 0);
    }

    /// The real OS Trash, round trip: a temp file goes to the Trash and comes back (run once with
    /// `cargo test --lib trash -- --ignored`; it leaves nothing in the Trash).
    #[test]
    #[ignore = "uses this computer's Trash"]
    fn trash_and_put_back_round_trip() {
        let t = tempfile::tempdir_in(std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)).unwrap();
        let lib = t.path().join("Photos");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        let f = lib.join("siftshot-trash-test.ARW");
        std::fs::write(&f, b"round trip").unwrap();
        let out = send_all(&lib, std::slice::from_ref(&f), 1).unwrap();
        assert!(out.errors.is_empty() && out.files == 1, "{:?}", out.errors);
        assert!(!f.exists());
        let (n, errors) = put_back(Path::new(out.log.as_deref().unwrap())).unwrap();
        assert!(errors.is_empty() && n == 1, "{errors:?}");
        assert_eq!(std::fs::read(&f).unwrap(), b"round trip");
        assert!(put_back(Path::new(out.log.as_deref().unwrap())).is_err(), "only once");
    }

    #[test]
    fn rejects_are_whole_shots_with_their_sidecars() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path();
        let day = lib.join("2026/2026-11-21");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        for f in ["DSC1.ARW", "DSC1.JPG", "DSC1.xmp", "DSC2.ARW"] {
            std::fs::write(day.join(f), b"not really a photo").unwrap();
        }
        std::fs::write(lib.join(".siftshot/flags.json"), r#"{"2026/2026-11-21/DSC1.ARW":"reject","2026/2026-11-21/DSC2.ARW":"pick"}"#)
            .unwrap();
        let (shots, mut files, bytes) = rejects_in(&day);
        files.sort();
        assert_eq!(shots, 1);
        assert_eq!(files, vec![day.join("DSC1.ARW"), day.join("DSC1.JPG"), day.join("DSC1.xmp")]);
        assert_eq!(bytes, 3 * 18);
    }
}
