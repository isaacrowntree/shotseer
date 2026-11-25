//! Merge old camera dumps into one library (and their exports beside it).
//!
//! Finds folders like `100MSDCF`, `1013MSDCF`, `DCIM` anywhere under the
//! roots you give it, then plans:
//! * camera originals → `<library>/{year}/{date}` (moved; RAW + JPEG + .xmp stay together)
//! * exports mixed into dumps (EXIF Software = an editor) → `<exports>/From old dumps/<dump>/…`
//! * named export folders → `<exports>/<name>/…` as they are
//! * duplicates (same name, size, shot time and content) → left in place, reported
//!
//! It keeps a Lightroom catalog pointing at everything that moved.

use crate::config::Settings;
use crate::library::{STATE_DIR, hash_file};
use crate::media::{Item, Kind};
use crate::plan::{self, Mode, Plan, PlanOptions, Progress, StreamOptions};
use anyhow::{Context, Result, bail};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Is this folder name a camera dump? (`100MSDCF`, `1013MSDCF`, `DCIM`, `100CANON`, `101_FUJI`…)
pub fn is_dump_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    if n == "DCIM" {
        return true;
    }
    let digits = n.chars().take_while(|c| c.is_ascii_digit()).count();
    (3..=4).contains(&digits) && n.len() > digits && n[digits..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Camera dump folders under `roots` (not descending into a dump once found).
pub fn find_dumps(roots: &[PathBuf], skip: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for r in roots {
        let mut it = WalkDir::new(r).min_depth(1).max_depth(4).into_iter().filter_entry(|e| !crate::library::skip_dir(e));
        while let Some(Ok(e)) = it.next() {
            if !e.file_type().is_dir() {
                continue;
            }
            let p = e.path();
            let name = e.file_name().to_string_lossy();
            if name.starts_with('.') || name.starts_with('$') || skip.iter().any(|s| p.starts_with(s)) {
                it.skip_current_dir();
                continue;
            }
            if is_dump_name(&name) {
                out.push(p.to_path_buf());
                it.skip_current_dir();
            }
        }
    }
    // Camera order: 100MSDCF before 1001MSDCF (numeric prefix, then name).
    out.sort_by_key(|p| {
        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let num: u32 = n.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(u32::MAX);
        (p.parent().map(Path::to_path_buf), num, n)
    });
    out
}

#[derive(Debug, Clone)]
pub struct MergeOptions {
    pub library: PathBuf,
    pub exports: PathBuf,
    pub layout: String,
    pub day_starts_at_hour: u32,
    pub verify: bool,
}

impl MergeOptions {
    pub fn new(library: PathBuf, exports: PathBuf, s: &Settings) -> Self {
        MergeOptions { library, exports, layout: s.photos.layout.clone(), day_starts_at_hour: s.day_starts_at_hour, verify: s.verify }
    }
}

pub struct MergePlan {
    pub originals: Plan,
    /// Exports to move: (from, to).
    pub exports: Vec<(PathBuf, PathBuf)>,
    /// Identical copies left where they are: (file, the copy that is kept). An empty kept path marks
    /// a twin (JPEG, .xmp) left beside its duplicate RAW: it has no identical copy of its own.
    pub duplicates: Vec<(PathBuf, PathBuf)>,
    /// Files the library's ledger says were organised before (and are still there), left in place.
    pub already_imported: Vec<PathBuf>,
    /// Files left alone (videos, unknown types).
    pub left: Vec<PathBuf>,
    pub dumps: Vec<PathBuf>,
}

impl MergePlan {
    /// Exact duplicates only: files with an identical copy kept elsewhere (safe to delete later).
    /// Twins left beside a duplicate are not counted: they may be the only copy.
    pub fn exact_duplicates(&self) -> impl Iterator<Item = &(PathBuf, PathBuf)> {
        self.duplicates.iter().filter(|(_, kept)| !kept.as_os_str().is_empty())
    }
    /// Bytes of [`MergePlan::exact_duplicates`].
    pub fn duplicate_bytes(&self) -> u64 {
        self.exact_duplicates().filter_map(|(f, _)| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
    }
    pub fn original_bytes(&self) -> u64 {
        self.originals.copies.iter().map(|c| c.item.size).sum()
    }
    pub fn export_bytes(&self) -> u64 {
        self.exports.iter().filter_map(|(f, _)| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
    }
}

/// Plan a merge. `dumps` are camera dump folders (searched recursively);
/// `export_folders` are folders of exports to move as they are.
pub fn plan_merge(dumps: &[PathBuf], export_folders: &[PathBuf], o: &MergeOptions) -> Result<MergePlan> {
    plan_merge_named(dumps, &[], export_folders, o)
}

/// Like [`plan_merge`], plus `named` folders of originals (e.g. `Sam`) whose
/// shooting days take the folder's name: `2025-03-02 Sam`.
pub fn plan_merge_named(dumps: &[PathBuf], named: &[PathBuf], export_folders: &[PathBuf], o: &MergeOptions) -> Result<MergePlan> {
    let all: Vec<PathBuf> = dumps.iter().chain(named).cloned().collect();
    let dumps = &all[..];
    let named_set: HashSet<&PathBuf> = named.iter().collect();
    let mut day_names: HashMap<String, String> = HashMap::new();
    let ours = |p: &Path| p.starts_with(&o.library) || p.starts_with(&o.exports);
    let mut originals: Vec<Item> = vec![];
    let mut exports: Vec<(PathBuf, PathBuf)> = vec![];
    let mut left = vec![];
    let mut taken_targets: HashSet<PathBuf> = HashSet::new();

    for dump in dumps {
        let dump_name = dump.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut items = crate::card::scan_with(dump, true);
        items.retain(|i| !ours(&i.path));
        // A photo group (RAW + JPEG + xmp) is an export only if its main file is.
        let export_groups: HashSet<String> = items
            .iter()
            .filter(|i| matches!(i.kind, Kind::Raw | Kind::Jpeg | Kind::Rendered))
            .fold(HashMap::<&str, (bool, bool)>::new(), |mut m, i| {
                let e = m.entry(i.group.as_str()).or_insert((true, false));
                e.0 &= i.export; // every image in the group is an export
                e.1 = true;
                m
            })
            .into_iter()
            .filter(|(_, (all_export, any))| *all_export && *any)
            .map(|(g, _)| g.to_string())
            .collect();
        if named_set.contains(dump) {
            for i in items.iter().filter(|i| !i.kind.is_video()) {
                let day = (i.taken - chrono::Duration::hours(o.day_starts_at_hour as i64)).date().format("%Y-%m-%d").to_string();
                day_names.entry(day).or_insert_with(|| dump_name.clone());
            }
        }
        for i in items {
            if i.kind.is_video() {
                left.push(i.path);
            } else if export_groups.contains(&i.group) {
                let rel = i.path.strip_prefix(dump).unwrap_or(&i.path);
                let to = free_name(&o.exports.join("From old dumps").join(&dump_name).join(rel), &mut taken_targets);
                exports.push((i.path, to));
            } else {
                originals.push(i);
            }
        }
    }

    for folder in export_folders {
        let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let base = if name.eq_ignore_ascii_case("export") || name.eq_ignore_ascii_case("exports") {
            o.exports.clone()
        } else {
            o.exports.join(&name)
        };
        for e in
            WalkDir::new(folder).into_iter().filter_entry(|e| !crate::library::skip_dir(e)).flatten().filter(|e| e.file_type().is_file())
        {
            if ours(e.path()) || e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let rel = e.path().strip_prefix(folder).unwrap();
            let to = free_name(&base.join(rel), &mut taken_targets);
            exports.push((e.path().to_path_buf(), to));
        }
    }

    // Identical originals in several dumps: keep the first, leave the rest in place.
    let mut duplicates = vec![];
    // Candidates share size and shot time (names may differ); content hashes decide.
    let mut by_key: HashMap<(u64, chrono::NaiveDateTime), Vec<usize>> = HashMap::new();
    for (i, it) in originals.iter().enumerate() {
        by_key.entry((it.size, it.taken)).or_default().push(i);
    }
    let mut drop: HashSet<usize> = HashSet::new();
    for idxs in by_key.values().filter(|v| v.len() > 1) {
        let mut kept: Vec<(usize, String)> = vec![];
        for &i in idxs {
            let h = hash_file(&originals[i].path)?;
            if let Some((k, _)) = kept.iter().find(|(_, kh)| *kh == h) {
                duplicates.push((originals[i].path.clone(), originals[*k].path.clone()));
                drop.insert(i);
            } else {
                kept.push((i, h));
            }
        }
    }
    // A duplicate primary (the RAW, or the picture of a group without one) takes its whole group
    // with it (its JPEG/xmp twins stay together). A duplicate JPEG beside a unique RAW doesn't: that
    // RAW and its .xmp edits still move together.
    let raw_groups: HashSet<String> = originals.iter().filter(|i| i.kind == Kind::Raw).map(|i| i.group.clone()).collect();
    let is_primary = |i: &Item| i.kind == Kind::Raw || (matches!(i.kind, Kind::Jpeg | Kind::Rendered) && !raw_groups.contains(&i.group));
    let dup_groups: HashSet<String> = drop.iter().filter(|&&i| is_primary(&originals[i])).map(|&i| originals[i].group.clone()).collect();
    let mut kept_items = vec![];
    for (i, it) in originals.into_iter().enumerate() {
        if drop.contains(&i) {
            continue;
        }
        if dup_groups.contains(&it.group) && !is_primary(&it) {
            // twin of a dropped duplicate: stays with it
            duplicates.push((it.path.clone(), PathBuf::new()));
            continue;
        }
        kept_items.push(it);
    }

    let opts = PlanOptions {
        photos: Some(StreamOptions { dest: o.library.clone(), layout: o.layout.clone(), keep_companions: true, backup: None }),
        videos: None,
        day_starts_at_hour: o.day_starts_at_hour,
        mode: Mode::Move,
        only_groups: None,
        day_names,
        video_names: HashMap::new(),
        segment: None,
        verify: o.verify,
    };
    let anchor = dumps.first().cloned().unwrap_or_else(|| o.library.clone());
    let mut originals = plan::build_from_items(&anchor, kept_items, &opts)?;
    // Anything the library already has (by content) is a duplicate too, and anything its ledger
    // says was organised before (and is still where it went) is reported as such…
    let mut stay_groups: HashSet<String> = HashSet::new();
    let mut already_imported = vec![];
    for (it, why) in &originals.skipped {
        let holds = match why {
            plan::Skip::Duplicate(d) => {
                duplicates.push((it.path.clone(), d.clone()));
                true
            }
            plan::Skip::AlreadyImported => {
                already_imported.push(it.path.clone());
                true
            }
            _ => false,
        };
        // …and when that's the shot's primary file, its .xmp / JPEG twins stay with it rather than
        // moving alone. A duplicate JPEG never holds back a unique RAW.
        if holds && is_primary(it) {
            stay_groups.insert(it.group.clone());
        }
    }
    if !stay_groups.is_empty() {
        let (stay, go): (Vec<_>, Vec<_>) = originals.copies.drain(..).partition(|c| stay_groups.contains(&c.item.group));
        originals.copies = go;
        for c in stay {
            if let Some(sum) = originals.summary.get_mut(&plan::Stream::Photos) {
                sum.new_files -= 1;
                sum.new_bytes -= c.item.size;
            }
            duplicates.push((c.item.path, PathBuf::new()));
        }
    }
    Ok(MergePlan { originals, exports, duplicates, already_imported, left, dumps: dumps.to_vec() })
}

fn free_name(want: &Path, taken: &mut HashSet<PathBuf>) -> PathBuf {
    let mut p = want.to_path_buf();
    let mut n = 1;
    while p.exists() || taken.contains(&p) {
        let stem = want.file_stem().unwrap_or_default().to_string_lossy();
        let ext = want.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        p = want.with_file_name(format!("{stem}_{n}{ext}"));
        n += 1;
    }
    taken.insert(p.clone());
    p
}

/// Move one file: rename on the same drive, else copy + verify + delete.
pub fn move_file(from: &Path, to: &Path, verify: bool) -> Result<()> {
    if to.exists() {
        bail!("{} already exists", to.display());
    }
    std::fs::create_dir_all(to.parent().unwrap())?;
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let md = std::fs::metadata(from)?;
    let tmp = to.with_file_name(format!(".{}.siftshot-part", to.file_name().unwrap().to_string_lossy()));
    std::fs::copy(from, &tmp).with_context(|| format!("copying {}", from.display()))?;
    if std::fs::metadata(&tmp)?.len() != md.len() || (verify && hash_file(&tmp)? != hash_file(from)?) {
        let _ = std::fs::remove_file(&tmp);
        bail!("copy of {} did not verify", from.display());
    }
    std::fs::File::options().write(true).open(&tmp)?.set_times(std::fs::FileTimes::new().set_modified(md.modified()?))?;
    std::fs::rename(&tmp, to)?;
    std::fs::remove_file(from)?;
    Ok(())
}

pub struct MergeOutcome {
    pub moved: usize,
    pub exports_moved: usize,
    pub errors: Vec<(PathBuf, String)>,
    pub log: PathBuf,
    pub relink: Option<crate::lightroom::RelinkReport>,
}

/// Carry out a merge. With a Lightroom catalog: refuses while Lightroom is open,
/// backs the catalog up *before* moving anything, then relinks.
pub fn execute(plan: MergePlan, o: &MergeOptions, catalog: Option<&Path>, progress: &Progress) -> Result<MergeOutcome> {
    let backup = match catalog {
        Some(c) => {
            if crate::lightroom::lock_file(c).exists() {
                bail!("Lightroom has the catalog open. Quit Lightroom, then run the merge again.");
            }
            Some(crate::lightroom::backup(c)?)
        }
        None => None,
    };
    let state = o.library.join(STATE_DIR);
    std::fs::create_dir_all(&state)?;
    let log_path = state.join(format!("merge-{}.tsv", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    let mut log = std::io::BufWriter::new(std::fs::File::create(&log_path)?);
    writeln!(log, "# siftshot merge log: from<TAB>to. Undo with: siftshot merge --undo \"{}\"", log_path.display())?;
    if let (Some(c), Some(b)) = (catalog, &backup) {
        writeln!(log, "# catalog\t{}\t{}", c.display(), b.display())?;
    }
    log.flush()?;

    drop(log); // execute appends each move as it lands, so a crash mid-merge can still be undone
    let mut originals = plan.originals;
    originals.move_log = Some(log_path.clone());
    let out = plan::execute(originals, progress);
    let mut moves = out.moves.clone();
    let mut log = std::io::BufWriter::new(std::fs::OpenOptions::new().append(true).open(&log_path)?);
    let mut errors = out.errors;
    let mut exports_moved = 0;
    for (f, t) in &plan.exports {
        if progress.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        *progress.current.lock().unwrap() = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match move_file(f, t, o.verify) {
            Ok(()) => {
                exports_moved += 1;
                writeln!(log, "{}\t{}", f.display(), t.display())?;
                moves.push((f.clone(), t.clone()));
            }
            Err(e) => errors.push((f.clone(), format!("{e:#}"))),
        }
    }
    log.flush()?;
    drop(log);

    let relink = match catalog {
        Some(c) => {
            let mut cat = crate::lightroom::Catalog::open_for_relink(c)?;
            let mut r = crate::lightroom::relink(&mut cat, &moves, &[o.library.clone(), o.exports.clone()])?;
            r.backup = backup;
            Some(r)
        }
        None => None,
    };
    // Tidy: remove folders the merge emptied (never folders that still hold anything).
    for d in &plan.dumps {
        remove_empty_dirs(d);
    }
    Ok(MergeOutcome { moved: out.copied, exports_moved, errors, log: log_path, relink })
}

fn remove_empty_dirs(root: &Path) {
    let mut dirs: Vec<PathBuf> = WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(&d); // only succeeds when empty
    }
}

/// Undo a merge from its log: move every file back, take the originals it moved back out of the
/// library's import ledger (so organising them again works), restore the catalog backup.
pub fn undo(log: &Path) -> Result<(usize, Vec<(PathBuf, String)>)> {
    let text = std::fs::read_to_string(log)?;
    let mut catalog: Option<(PathBuf, PathBuf)> = None;
    // (from, to, ledger key: originals only, exports aren't in the ledger)
    let mut moves: Vec<(PathBuf, PathBuf, Option<String>)> = vec![];
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# catalog\t") {
            let (c, b) = rest.split_once('\t').context("bad catalog line")?;
            catalog = Some((c.into(), b.into()));
        } else if !line.starts_with('#') {
            let mut cols = line.split('\t');
            if let (Some(f), Some(t)) = (cols.next(), cols.next()) {
                moves.push((PathBuf::from(f), PathBuf::from(t), cols.next().filter(|k| !k.is_empty()).map(str::to_string)));
            }
        }
    }
    if let Some((c, _)) = &catalog
        && crate::lightroom::lock_file(c).exists()
    {
        bail!("Lightroom has the catalog open. Quit Lightroom, then undo again.");
    }
    let mut errors = vec![];
    let mut n = 0;
    let mut forget: HashSet<String> = HashSet::new();
    for (f, t, key) in moves.iter().rev() {
        match move_file(t, f, true) {
            Ok(()) => {
                n += 1;
                forget.extend(key.clone());
            }
            Err(e) => errors.push((t.clone(), format!("{e:#}"))),
        }
    }
    // The log lives in `<library>/.siftshot/`.
    if let Some(library) = log.parent().filter(|d| d.file_name().is_some_and(|n| n == STATE_DIR)).and_then(Path::parent)
        && !forget.is_empty()
        && let Err(e) = crate::library::forget(library, &forget)
    {
        errors.push((library.join(STATE_DIR).join("imported.tsv"), format!("taking the moved-back files out of the ledger: {e:#}")));
    }
    if let Some((c, b)) = catalog {
        std::fs::copy(&b, &c).with_context(|| format!("restoring catalog from {}", b.display()))?;
    }
    Ok((n, errors))
}
