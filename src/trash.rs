//! The one way Siftshot deletes a photo (J9-05): to the OS Trash / Recycle Bin, never for good,
//! from an explicit button or menu item with a confirm (never a key, ui-decisions D4). Only shots
//! flagged Reject go ("Move Rejects to Trash", from any view: a day, a month, a year, the whole
//! library, search results, a collection, the selection), each whole: RAW, JPEG and sidecars. Every batch is logged in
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
    /// The batches' logs, for Put Back (one per library the files were in; empty when nothing went).
    pub logs: Vec<String>,
}

/// What "Move Rejects to Trash" would send: the reject shots and their files.
#[derive(Debug, Clone, Default)]
pub struct Rejects {
    pub shots: usize,
    pub files: Vec<PathBuf>,
    pub bytes: u64,
}

/// The files of the shots flagged Reject in a library day (its segments included): each shot's
/// RAW, JPEG and sidecars. Reads only.
pub fn rejects_in(day: &Path) -> (usize, Vec<PathBuf>, u64) {
    let r = rejects_of(&[day.to_path_buf()], &[]);
    (r.shots, r.files, r.bytes)
}

/// The rejects among a view's photos: every shot flagged Reject in these day folders (segments
/// included), and those among these shots (named by any of their files: search results, a
/// collection, a selection). Flags are read from the library, never taken from the caller; each shot
/// counts once and goes whole (RAW, JPEG, sidecars). Reads only.
pub fn rejects_of(days: &[PathBuf], shots: &[PathBuf]) -> Rejects {
    use std::collections::{BTreeSet, HashSet};
    let mut out = Rejects::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut take = |s: &crate::browse::Shot, out: &mut Rejects| {
        if s.flag.as_deref() != Some("reject") || s.files.is_empty() || !seen.insert(s.files[0].path.clone()) {
            return;
        }
        out.shots += 1;
        for f in &s.files {
            let p = PathBuf::from(&f.path);
            if let Some(stem) = p.file_stem() {
                let xmp = p.with_file_name(format!("{}.xmp", stem.to_string_lossy()));
                if xmp.is_file() && !out.files.contains(&xmp) {
                    out.files.push(xmp);
                }
            }
            if !out.files.contains(&p) {
                out.files.push(p);
            }
        }
    };
    for d in days {
        for s in crate::browse::shots_in(d) {
            take(&s, &mut out);
        }
    }
    let wanted: HashSet<&Path> = shots.iter().map(PathBuf::as_path).collect();
    let dirs: BTreeSet<&Path> = shots.iter().filter_map(|p| p.parent()).collect();
    for dir in dirs {
        for s in crate::browse::shots_in(dir) {
            if s.files.iter().any(|f| wanted.contains(Path::new(&f.path))) {
                take(&s, &mut out);
            }
        }
    }
    out.bytes = out.files.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
    out
}

/// Send rejects to the Trash, a logged batch per library they're in (search spans the photo and
/// video libraries). A file in no library is refused, not sent.
pub fn send_rejects(r: &Rejects) -> Result<Trashed> {
    let mut by_lib: std::collections::BTreeMap<PathBuf, Vec<PathBuf>> = Default::default();
    for f in &r.files {
        let lib = crate::library::root_of(f).with_context(|| format!("{} isn't in a Siftshot library", f.display()))?;
        by_lib.entry(lib).or_default().push(f.clone());
    }
    let mut out = Trashed { shots: r.shots, ..Default::default() };
    for (lib, files) in by_lib {
        let t = send_all(&lib, &files, 0)?;
        out.files += t.files;
        out.bytes += t.bytes;
        out.errors.extend(t.errors);
        out.logs.extend(t.logs);
    }
    Ok(out)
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
        out.logs.push(log.display().to_string());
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
        assert!(none.logs.is_empty() && none.files == 0);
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
        let (n, errors) = put_back(Path::new(&out.logs[0])).unwrap();
        assert!(errors.is_empty() && n == 1, "{errors:?}");
        assert_eq!(std::fs::read(&f).unwrap(), b"round trip");
        assert!(put_back(Path::new(&out.logs[0])).is_err(), "only once");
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

    /// From any view: the rejects among given shots (a search's results), whole, counted once even
    /// when a shot is named by both its RAW and its JPEG, or by a day folder too; picks never go.
    #[test]
    fn rejects_among_shots_and_days() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path();
        let a = lib.join("2026/2026-11-21");
        let b = lib.join("2026/2026-11-22");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        for f in ["DSC1.ARW", "DSC1.JPG", "DSC2.ARW"] {
            std::fs::write(a.join(f), b"x").unwrap();
        }
        for f in ["DSC3.ARW", "DSC4.ARW"] {
            std::fs::write(b.join(f), b"x").unwrap();
        }
        std::fs::write(
            lib.join(".siftshot/flags.json"),
            r#"{"2026/2026-11-21/DSC1.ARW":"reject","2026/2026-11-21/DSC2.ARW":"pick","2026/2026-11-22/DSC3.ARW":"reject","2026/2026-11-22/DSC4.ARW":"reject"}"#,
        )
        .unwrap();
        // The RAW and JPEG of one reject and a pick, by their files, plus day b: three rejects.
        let r = rejects_of(std::slice::from_ref(&b), &[a.join("DSC1.ARW"), a.join("DSC1.JPG"), a.join("DSC2.ARW"), b.join("DSC3.ARW")]);
        let mut files = r.files.clone();
        files.sort();
        assert_eq!(r.shots, 3);
        assert_eq!(files, vec![a.join("DSC1.ARW"), a.join("DSC1.JPG"), b.join("DSC3.ARW"), b.join("DSC4.ARW")]);
        // Only the named shots: day b's other reject stays.
        let only = rejects_of(&[], &[b.join("DSC3.ARW")]);
        assert_eq!((only.shots, only.files.clone()), (1, vec![b.join("DSC3.ARW")]));
    }
}
