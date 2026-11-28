//! Merge old dumps + keep a Lightroom catalog in sync.

use rusqlite::{Connection, params};
use siftshot::config::Settings;
use siftshot::lightroom::{self, lr_dir};
use siftshot::merge::{self, MergeOptions};
use siftshot::plan::Progress;
use std::fs;
use std::path::{Path, PathBuf};

fn tiff(taken: &str, software: &str, seed: &str) -> Vec<u8> {
    // IFD0 { Make, Software, ExifIFD } → { DateTimeOriginal }
    let make = b"SONY\0".to_vec();
    let mut sw = software.as_bytes().to_vec();
    sw.push(0);
    let mut dt = taken.as_bytes().to_vec();
    dt.push(0);
    let ifd0 = 8u32;
    let ifd0_len = 2 + 3 * 12 + 4;
    let exif = ifd0 + ifd0_len;
    let exif_len = 2 + 12 + 4;
    let make_off = exif + exif_len;
    let sw_off = make_off + make.len() as u32;
    let dt_off = sw_off + sw.len() as u32;
    let mut b: Vec<u8> = b"II*\0".to_vec();
    b.extend(ifd0.to_le_bytes());
    let e = |b: &mut Vec<u8>, tag: u16, ty: u16, n: u32, v: u32| {
        b.extend(tag.to_le_bytes());
        b.extend(ty.to_le_bytes());
        b.extend(n.to_le_bytes());
        b.extend(v.to_le_bytes());
    };
    b.extend(3u16.to_le_bytes());
    e(&mut b, 0x010F, 2, make.len() as u32, make_off);
    e(&mut b, 0x0131, 2, sw.len() as u32, sw_off);
    e(&mut b, 0x8769, 4, 1, exif);
    b.extend(0u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    e(&mut b, 0x9003, 2, 20, dt_off);
    b.extend(0u32.to_le_bytes());
    b.extend(make);
    b.extend(sw);
    b.extend(dt);
    b.extend(seed.repeat(40).as_bytes());
    b
}
fn jpeg(taken: &str, software: &str, seed: &str) -> Vec<u8> {
    let t = tiff(taken, software, "");
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE1];
    b.extend(((t.len() + 8) as u16).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(t);
    b.extend([0xFF, 0xFE]);
    b.extend(((seed.len() + 2) as u16).to_be_bytes());
    b.extend(seed.as_bytes());
    b.extend([0xFF, 0xD9]);
    b
}

/// A minimal catalog with Lightroom's real table/index shapes for the parts siftshot touches.
fn make_catalog(path: &Path, files: &[&Path]) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(
        "CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, absolutePath UNIQUE NOT NULL DEFAULT '', name NOT NULL DEFAULT '', relativePathFromCatalog);
         CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, parentId INTEGER, pathFromRoot NOT NULL DEFAULT '', rootFolder INTEGER NOT NULL DEFAULT 0, visibility INTEGER);
         CREATE UNIQUE INDEX index_AgLibraryFolder_rootFolderAndPath ON AgLibraryFolder(rootFolder, pathFromRoot);
         CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, baseName NOT NULL DEFAULT '', errorMessage, errorTime, extension NOT NULL DEFAULT '', externalModTime, folder INTEGER NOT NULL DEFAULT 0, idx_filename NOT NULL DEFAULT '', importHash, lc_idx_filename NOT NULL DEFAULT '', lc_idx_filenameExtension NOT NULL DEFAULT '', md5, modTime, originalFilename NOT NULL DEFAULT '', sidecarExtensions);
         CREATE UNIQUE INDEX index_AgLibraryFile_nameAndFolder ON AgLibraryFile(lc_idx_filename, folder);
         CREATE TABLE Adobe_variablesTable (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, name, type, value NOT NULL DEFAULT '');
         INSERT INTO Adobe_variablesTable VALUES (1, 'v1', 'Adobe_entityIDCounter', NULL, 100.0);",
    )
    .unwrap();
    let mut id = 1000;
    for f in files {
        let dir = f.parent().unwrap();
        let abs = lr_dir(dir);
        id += 1;
        c.execute("INSERT OR IGNORE INTO AgLibraryRootFolder VALUES (?1, ?2, ?3, 'x', NULL)", params![id, format!("r{id}"), abs]).unwrap();
        let root: i64 = c.query_row("SELECT id_local FROM AgLibraryRootFolder WHERE absolutePath = ?1", [&abs], |r| r.get(0)).unwrap();
        id += 1;
        c.execute("INSERT OR IGNORE INTO AgLibraryFolder VALUES (?1, ?2, NULL, '', ?3, NULL)", params![id, format!("f{id}"), root])
            .unwrap();
        let folder: i64 =
            c.query_row("SELECT id_local FROM AgLibraryFolder WHERE rootFolder = ?1 AND pathFromRoot = ''", [root], |r| r.get(0)).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let (base, ext) = name.rsplit_once('.').unwrap();
        id += 1;
        c.execute(
            "INSERT INTO AgLibraryFile (id_local, id_global, baseName, extension, folder, idx_filename, lc_idx_filename, lc_idx_filenameExtension, originalFilename) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?6)",
            params![id, format!("x{id}"), base, ext, folder, name, name.to_lowercase(), ext.to_lowercase()],
        )
        .unwrap();
    }
}

fn catalog_paths(path: &Path) -> Vec<String> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare(
            "SELECT r.absolutePath || fo.pathFromRoot || f.idx_filename FROM AgLibraryFile f
             JOIN AgLibraryFolder fo ON f.folder = fo.id_local JOIN AgLibraryRootFolder r ON fo.rootFolder = r.id_local ORDER BY 1",
        )
        .unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

fn files_under(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".siftshot")
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    v.sort();
    v
}

#[test]
fn finds_dump_folders() {
    for n in ["100MSDCF", "1013MSDCF", "DCIM", "101_FUJI", "100CANON"] {
        assert!(merge::is_dump_name(n), "{n}");
    }
    for n in ["Export", "2026", "2026-11-08", "Library", "100"] {
        assert!(!merge::is_dump_name(n), "{n}");
    }
}

#[test]
fn merges_dumps_relinks_lightroom_and_undoes() {
    let t = tempfile::tempdir().unwrap();
    let photos = t.path().join("Photos");
    let d1 = photos.join("100MSDCF");
    let d2 = photos.join("1001MSDCF");
    let sub = d1.join("2025-11-01");
    for d in [&d1, &d2, &sub] {
        fs::create_dir_all(d).unwrap();
    }
    let cam = "ILCE-7M4 v2.00";
    let lr = "Adobe Photoshop Lightroom Classic 13.3 (Windows)";
    // d1: RAW + xmp edits, a camera JPEG, an export mixed in, and a nested day folder.
    fs::write(d1.join("DSC00001.ARW"), tiff("2024:06:04 07:04:28", cam, "a")).unwrap();
    fs::write(d1.join("DSC00001.xmp"), b"<x:xmpmeta/>").unwrap();
    fs::write(d1.join("DSC00002.JPG"), jpeg("2024:06:04 08:00:00", cam, "b")).unwrap();
    fs::write(d1.join("DSC00002-Edit.jpg"), jpeg("2024:06:04 08:00:00", lr, "export")).unwrap();
    fs::write(sub.join("DSC09000.ARW"), tiff("2025:11:01 20:00:00", cam, "c")).unwrap();
    // d2: a reformat name clash (different photo) and an exact duplicate of d1's RAW.
    fs::write(d2.join("DSC00001.ARW"), tiff("2025:01:01 10:00:00", cam, "other")).unwrap();
    fs::copy(d1.join("DSC00001.ARW"), d2.join("DSC00099.ARW")).unwrap_or_default();
    fs::write(d2.join("DSC00099.ARW"), fs::read(d1.join("DSC00001.ARW")).unwrap()).unwrap();
    // A RAW already in the library (by content) with an .xmp: both must stay put.
    let library_pre = photos.join("Library").join("2023").join("2023-01-01");
    fs::create_dir_all(&library_pre).unwrap();
    fs::write(library_pre.join("KEEP.ARW"), tiff("2023:01:01 10:00:00", cam, "lib")).unwrap();
    fs::write(d2.join("DSC05555.ARW"), tiff("2023:01:01 10:00:00", cam, "lib")).unwrap();
    fs::write(d2.join("DSC05555.xmp"), b"<x:xmpmeta/>").unwrap();
    // A named export folder.
    let named = photos.join("Export").join("Maria Birthday");
    fs::create_dir_all(&named).unwrap();
    fs::write(named.join("DSC00002.jpg"), jpeg("2024:06:04 08:00:00", lr, "final")).unwrap();

    let catalog = t.path().join("Lightroom Catalog.lrcat");
    let tracked: Vec<PathBuf> =
        vec![d1.join("DSC00001.ARW"), d1.join("DSC00002.JPG"), sub.join("DSC09000.ARW"), d2.join("DSC00001.ARW"), d2.join("DSC00099.ARW")];
    make_catalog(&catalog, &tracked.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    let before_catalog = fs::read(&catalog).unwrap();

    let library = photos.join("Library");
    let exports = photos.join("Exports");
    let o = MergeOptions::new(library.clone(), exports.clone(), &Settings::default());
    let dumps = merge::find_dumps(std::slice::from_ref(&photos), &[library.clone(), exports.clone()]);
    assert_eq!(dumps, vec![d1.clone(), d2.clone()]);
    let plan = merge::plan_merge(&dumps, &[photos.join("Export")], &o).unwrap();
    let dups: Vec<String> = plan.duplicates.iter().map(|(f, _)| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(dups.len(), 3, "{dups:?}");
    for d in ["DSC00099.ARW", "DSC05555.ARW", "DSC05555.xmp"] {
        assert!(dups.contains(&d.to_string()), "{d} stays put: {dups:?}");
    }

    // Lightroom open → refuse before touching anything.
    fs::write(lightroom::lock_file(&catalog), b"").unwrap();
    let blocked =
        merge::execute(merge::plan_merge(&dumps, &[photos.join("Export")], &o).unwrap(), &o, Some(&catalog), &Progress::default());
    assert!(blocked.is_err());
    assert!(d1.join("DSC00001.ARW").exists());
    fs::remove_file(lightroom::lock_file(&catalog)).unwrap();

    let out = merge::execute(plan, &o, Some(&catalog), &Progress::default()).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert!(out.kept_sources.is_empty(), "moves on one drive are renames");
    assert_eq!(
        files_under(&library),
        [
            "2023/2023-01-01/KEEP.ARW",
            "2024/2024-06-04/DSC00001.ARW",
            "2024/2024-06-04/DSC00001.xmp",
            "2024/2024-06-04/DSC00002.JPG",
            "2025/2025-01-01/DSC00001.ARW",
            "2025/2025-11-01/DSC09000.ARW",
        ]
    );
    assert_eq!(files_under(&exports), ["From old dumps/100MSDCF/DSC00002-Edit.jpg", "Maria Birthday/DSC00002.jpg"]);
    // The duplicate stayed; emptied folders were tidied.
    assert!(d2.join("DSC00099.ARW").exists());
    assert!(d2.join("DSC05555.ARW").exists() && d2.join("DSC05555.xmp").exists(), "duplicate + its xmp stayed together");
    assert!(!sub.exists());

    let rel = out.relink.as_ref().unwrap();
    assert_eq!(rel.relinked, 4);
    assert!(rel.backup.as_ref().unwrap().exists());
    let lib = lr_dir(&library);
    let mut want = vec![
        format!("{lib}2024/2024-06-04/DSC00001.ARW"),
        format!("{lib}2024/2024-06-04/DSC00002.JPG"),
        format!("{lib}2025/2025-01-01/DSC00001.ARW"),
        format!("{lib}2025/2025-11-01/DSC09000.ARW"),
        format!("{}DSC00099.ARW", lr_dir(&d2)),
    ];
    want.sort();
    assert_eq!(catalog_paths(&catalog), want, "Lightroom finds every photo where it now is");

    // Work done in Lightroom after the tidy-up (a new import), which undo must keep (J9-02).
    {
        let c = Connection::open(&catalog).unwrap();
        c.execute(
            "INSERT INTO AgLibraryFile (id_local, id_global, baseName, extension, folder, idx_filename, lc_idx_filename, lc_idx_filenameExtension, originalFilename) VALUES (99999, 'later', 'LATER', 'ARW', 0, 'LATER.ARW', 'later.arw', 'arw', 'LATER.ARW')",
            [],
        )
        .unwrap();
    }

    // The tidy-up is listed from its log, so Undo survives a restart (J9-01).
    let past = merge::list_logs(&library);
    assert_eq!(past.len(), 1);
    assert_eq!((past[0].files, past[0].undone.is_none()), (7, true), "{past:?}");

    // Undo: files back where they were, Lightroom pointed back at them, its later work kept.
    let (n, errors) = merge::undo(&out.log).unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(n, 7);
    assert!(d1.join("DSC00001.xmp").exists() && sub.join("DSC09000.ARW").exists() && named.join("DSC00002.jpg").exists());
    assert_ne!(fs::read(&catalog).unwrap(), before_catalog, "never the old catalog over newer work");
    let c = Connection::open(&catalog).unwrap();
    let later: i64 = c.query_row("SELECT count(*) FROM AgLibraryFile WHERE id_global = 'later'", [], |r| r.get(0)).unwrap();
    assert_eq!(later, 1, "Lightroom's work since the tidy-up is kept");
    let mut back = vec![
        format!("{}DSC00001.ARW", lr_dir(&d1)),
        format!("{}DSC00002.JPG", lr_dir(&d1)),
        format!("{}DSC09000.ARW", lr_dir(&sub)),
        format!("{}DSC00001.ARW", lr_dir(&d2)),
        format!("{}DSC00099.ARW", lr_dir(&d2)),
    ];
    back.sort();
    let mut now: Vec<String> = catalog_paths(&catalog).into_iter().filter(|p| !p.ends_with("LATER.ARW")).collect();
    now.sort();
    assert_eq!(now, back, "Lightroom finds every photo back where it was");
    assert!(merge::list_logs(&library)[0].undone.is_some(), "listed as undone");
    assert!(merge::undo(&out.log).is_err(), "an undone tidy-up can't be undone twice");
}

/// J9-03 / J9-04: originals on another drive are removed there only once a checksum-verified copy
/// is in the library and on the backup drive. Without a backup drive (or with it unplugged) they're
/// copied and stay; undo then removes only the library copies.
#[test]
fn originals_on_another_drive_go_only_with_a_verified_backup() {
    let t = tempfile::tempdir().unwrap();
    let cam = "ILCE-7M4 v2.00";
    let dump = t.path().join("OtherDrive/DCIM/100MSDCF");
    fs::create_dir_all(&dump).unwrap();
    fs::write(dump.join("DSC00001.ARW"), tiff("2024:06:04 07:04:28", cam, "a")).unwrap();
    fs::write(dump.join("DSC00002.ARW"), tiff("2024:06:04 07:05:28", cam, "b")).unwrap();
    let library = t.path().join("Photos");
    fs::create_dir_all(&library).unwrap();
    let exports = t.path().join("Exports");
    siftshot::plan::PRETEND_OTHER_DRIVE.set(true); // this thread's moves cross drives

    // No backup drive: copied, checked, originals stay.
    let mut s = Settings { verify: false, ..Default::default() }; // the import setting doesn't matter: Tidy always checks
    let o = MergeOptions::new(library.clone(), exports.clone(), &s);
    assert!(!o.removes_copied_originals());
    let out = merge::execute(merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap(), &o, None, &Progress::default()).unwrap();
    assert_eq!((out.moved, out.kept_sources.len()), (2, 2), "{:?}", out.errors);
    assert!(dump.join("DSC00001.ARW").exists() && library.join("2024/2024-06-04/DSC00001.ARW").exists());
    assert_eq!(merge::list_logs(&library)[0].kept, 2);
    let (n, errors) = merge::undo(&out.log).unwrap();
    assert!(errors.is_empty() && n == 2, "{errors:?}");
    assert!(!library.join("2024/2024-06-04/DSC00001.ARW").exists() && dump.join("DSC00001.ARW").exists(), "undo removed only the copy");

    // A backup drive that isn't plugged in counts as none.
    s.photos.backup = Some(t.path().join("Volumes/Backup/Photos"));
    let o = MergeOptions::new(library.clone(), exports.clone(), &s);
    assert!(!o.removes_copied_originals());

    // With the backup drive: copied to both, checked, then the originals go.
    let backup = t.path().join("Backup/Photos");
    fs::create_dir_all(&backup).unwrap();
    fs::write(backup.join("README"), b"backup").unwrap();
    s.photos.backup = Some(backup.clone());
    let o = MergeOptions::new(library.clone(), exports.clone(), &s);
    assert!(o.removes_copied_originals());
    let out = merge::execute(merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap(), &o, None, &Progress::default()).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!((out.moved, out.backed_up, out.kept_sources.len()), (2, 2, 0));
    assert!(!dump.join("DSC00001.ARW").exists());
    assert_eq!(fs::read(backup.join("2024/2024-06-04/DSC00001.ARW")).unwrap(), tiff("2024:06:04 07:04:28", cam, "a"));
    assert_eq!(fs::read(library.join("2024/2024-06-04/DSC00002.ARW")).unwrap(), tiff("2024:06:04 07:05:28", cam, "b"));
    siftshot::plan::PRETEND_OTHER_DRIVE.set(false);
}

/// Relink against a copy of a real Lightroom catalog (no files are touched):
///   SIFTSHOT_TEST_LRCAT=/path/to/copy.lrcat cargo test --test merge -- --ignored
#[test]
#[ignore]
fn relinks_a_real_catalog_copy() {
    let Some(src) = std::env::var_os("SIFTSHOT_TEST_LRCAT") else { return };
    let t = tempfile::tempdir().unwrap();
    let copy = t.path().join("copy.lrcat");
    fs::copy(&src, &copy).unwrap();
    let c = Connection::open(&copy).unwrap();
    let mut st = c
        .prepare(
            "SELECT r.absolutePath || fo.pathFromRoot, f.idx_filename FROM AgLibraryFile f
             JOIN AgLibraryFolder fo ON f.folder = fo.id_local JOIN AgLibraryRootFolder r ON fo.rootFolder = r.id_local LIMIT 500",
        )
        .unwrap();
    let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    drop(st);
    drop(c);
    let library = PathBuf::from("Z:/SiftshotTest/Library");
    let moves: Vec<(PathBuf, PathBuf)> = rows
        .iter()
        .enumerate()
        .map(|(i, (dir, name))| (PathBuf::from(format!("{dir}{name}")), library.join(format!("2026/2026-01-{:02}", i % 28 + 1)).join(name)))
        .collect();
    let before = Connection::open(&copy).unwrap().query_row("SELECT count(*) FROM AgLibraryFile", [], |r| r.get::<_, i64>(0)).unwrap();
    let mut cat = lightroom::Catalog::open_for_relink(&copy).unwrap();
    let r = lightroom::relink(&mut cat, &moves, std::slice::from_ref(&library)).unwrap();
    // Names can repeat across dumps (reformat clashes); the unique index forbids two in one folder,
    // which the real merge prevents with suffixes. Here every distinct (folder, name) must relink.
    assert!(r.relinked > 0 && r.relinked <= moves.len());
    let after = Connection::open(&copy).unwrap().query_row("SELECT count(*) FROM AgLibraryFile", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(before, after, "no photos lost from the catalog");
    println!("relinked {} of {} sampled files into {} new folders", r.relinked, moves.len(), r.new_folders);
}

/// J9-12: Stop ends the tidy-up after the file in hand, says it stopped, and the tidy-up is
/// still listed (its log is Undo's record).
#[test]
fn a_stopped_tidy_up_says_so_and_undo_has_its_record() {
    let t = tempfile::tempdir().unwrap();
    let cam = "ILCE-7M4 v2.00";
    let dump = t.path().join("Old/DCIM/100MSDCF");
    fs::create_dir_all(&dump).unwrap();
    fs::write(dump.join("DSC00001.ARW"), tiff("2024:06:04 07:04:28", cam, "a")).unwrap();
    fs::write(dump.join("DSC00002.ARW"), tiff("2024:06:04 07:05:28", cam, "b")).unwrap();
    let library = t.path().join("Photos");
    fs::create_dir_all(&library).unwrap();
    let o = MergeOptions::new(library.clone(), t.path().join("Exports"), &Settings::default());
    let plan = merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap();
    let progress = Progress::default();
    progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed); // Stop pressed straight away
    let out = merge::execute(plan, &o, None, &progress).unwrap();
    assert!(out.stopped, "the result says it stopped");
    assert_eq!(out.moved, 0);
    assert!(dump.join("DSC00001.ARW").exists() && dump.join("DSC00002.ARW").exists(), "nothing moved after Stop");
    let past = merge::list_logs(&library);
    assert_eq!((past.len(), past[0].files), (1, 0), "{past:?}");
}

/// A RAW tidied in from an old dump with a sidecar siftshot wrote elsewhere (another library, a
/// copy that left with its edit): the library gets that edit and its marks (ADR 0019).
#[test]
fn a_tidied_in_raw_brings_its_siftshot_edit_from_its_sidecar() {
    let t = tempfile::tempdir().unwrap();
    let cam = "ILCE-7M4 v2.00";
    let dump = t.path().join("Old/DCIM/100MSDCF");
    fs::create_dir_all(&dump).unwrap();
    fs::write(dump.join("DSC00001.ARW"), tiff("2024:06:04 07:04:28", cam, "a")).unwrap();
    let edit: siftshot::develop::Edit = serde_json::from_str(r#"{"exposure":0.4,"angle":1.25,"lens":"off"}"#).unwrap();
    let want =
        siftshot::xmp::Want { flag: Some("pick".into()), rating: Some(4), edit: edit.clone(), frame: Some((1.5, 1)), ..Default::default() };
    let xml = siftshot::xmp::merge(None, "ARW", &want, Default::default(), "2026-11-28T10:00:00+10:00").unwrap().xml.unwrap();
    fs::write(dump.join("DSC00001.xmp"), xml).unwrap();
    let library = t.path().join("Photos");
    fs::create_dir_all(&library).unwrap();
    let s = Settings::default();
    let o = MergeOptions::new(library.clone(), t.path().join("Exports"), &s);
    let out = merge::execute(merge::plan_merge(std::slice::from_ref(&dump), &[], &o).unwrap(), &o, None, &Progress::default()).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let (rel, e) = siftshot::develop::load_edits(&library).into_iter().next().expect("the edit came along");
    assert!(rel.ends_with("DSC00001.ARW"), "{rel}");
    assert_eq!(e, edit.sanitize());
    assert_eq!(siftshot::library::load_flags(&library).get(&rel).map(String::as_str), Some("pick"));
    assert_eq!(siftshot::library::load_ratings(&library).get(&rel), Some(&4));
}
