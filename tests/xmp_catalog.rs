//! J6-02: a sidecar is never created for a photo Lightroom's catalog already has until the user
//! chooses (Settings `xmp.in_catalog`): Read Metadata from Files would replace catalog-only work.
//! Its own test binary: it owns the process's SHOTSEER_CONFIG.

use rusqlite::{Connection, params};
use shotseer::lightroom::lr_dir;
use std::fs;
use std::path::Path;

fn make_catalog(path: &Path, files: &[&Path]) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(
        "CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, absolutePath UNIQUE NOT NULL DEFAULT '', name NOT NULL DEFAULT '', relativePathFromCatalog);
         CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, parentId INTEGER, pathFromRoot NOT NULL DEFAULT '', rootFolder INTEGER NOT NULL DEFAULT 0, visibility INTEGER);
         CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, baseName NOT NULL DEFAULT '', extension NOT NULL DEFAULT '', folder INTEGER NOT NULL DEFAULT 0, idx_filename NOT NULL DEFAULT '', lc_idx_filename NOT NULL DEFAULT '', lc_idx_filenameExtension NOT NULL DEFAULT '', originalFilename NOT NULL DEFAULT '');",
    )
    .unwrap();
    let mut id = 1000;
    for f in files {
        let abs = lr_dir(f.parent().unwrap());
        id += 1;
        c.execute("INSERT OR IGNORE INTO AgLibraryRootFolder VALUES (?1, ?2, ?3, 'x', NULL)", params![id, format!("r{id}"), abs]).unwrap();
        let root: i64 = c.query_row("SELECT id_local FROM AgLibraryRootFolder WHERE absolutePath = ?1", [&abs], |r| r.get(0)).unwrap();
        id += 1;
        c.execute("INSERT OR IGNORE INTO AgLibraryFolder VALUES (?1, ?2, NULL, '', ?3, NULL)", params![id, format!("f{id}"), root])
            .unwrap();
        let folder: i64 = c.query_row("SELECT id_local FROM AgLibraryFolder WHERE rootFolder = ?1", [root], |r| r.get(0)).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let (base, ext) = name.rsplit_once('.').unwrap();
        id += 1;
        c.execute(
            "INSERT INTO AgLibraryFile VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?6)",
            params![id, format!("x{id}"), base, ext, folder, name, name.to_lowercase(), ext.to_lowercase()],
        )
        .unwrap();
    }
}

#[test]
fn sidecars_for_photos_lightroom_has_wait_for_the_users_choice() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("settings.json");
    // SAFETY: this test binary's only test that sets it, before any thread reads it.
    unsafe { std::env::set_var("SHOTSEER_CONFIG", &cfg) };
    let lib = t.path().join("Photos");
    let day = lib.join("2026/2026-11-21");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    fs::create_dir_all(&day).unwrap();
    for f in ["IN_LR.ARW", "NEW.ARW", "HAS_XMP.ARW"] {
        fs::write(day.join(f), b"not really a photo").unwrap();
    }
    fs::write(day.join("HAS_XMP.xmp"), include_str!("fixtures/xmp/lightroom-arw.xmp").replace("DSC00611", "HAS_XMP")).unwrap();
    let catalog = t.path().join("Lightroom/Catalog.lrcat");
    fs::create_dir_all(catalog.parent().unwrap()).unwrap();
    make_catalog(&catalog, &[&day.join("IN_LR.ARW"), &day.join("HAS_XMP.ARW")]);
    let mut s = shotseer::config::Settings { lightroom: Some(catalog.clone()), ..Default::default() };
    s.save().unwrap();

    let told = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let t2 = told.clone();
    shotseer::xmp::on_held(move |_| {
        t2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });

    // Ask (the default): the photo Lightroom has gets no new sidecar; the app is told; the flag is kept.
    shotseer::library::set_flag(&day.join("IN_LR.ARW"), Some("pick")).unwrap();
    assert!(!day.join("IN_LR.xmp").exists(), "held until the user chooses");
    assert_eq!(told.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(shotseer::xmp::held(), vec![day.join("IN_LR.ARW")]);
    assert_eq!(shotseer::library::load_flags(&lib).get("2026/2026-11-21/IN_LR.ARW").map(String::as_str), Some("pick"));
    // A photo Lightroom doesn't have, and one whose sidecar Lightroom already wrote, go as always.
    shotseer::library::set_flag(&day.join("NEW.ARW"), Some("pick")).unwrap();
    assert!(fs::read_to_string(day.join("NEW.xmp")).unwrap().contains("xmpDM:pick=\"1\""));
    shotseer::library::set_flag(&day.join("HAS_XMP.ARW"), Some("reject")).unwrap();
    assert!(fs::read_to_string(day.join("HAS_XMP.xmp")).unwrap().contains("xmpDM:pick=\"-1\""));

    // "Write anyway": the held sidecar is written now, and later ones go straight through.
    let (n, errors) = shotseer::xmp::release_held(true);
    assert!(errors.is_empty() && n == 1, "{errors:?}");
    assert!(fs::read_to_string(day.join("IN_LR.xmp")).unwrap().contains("xmpDM:pick=\"1\""));
    assert!(shotseer::xmp::held().is_empty());

    // J6-04: the day's preview counts what writing would do, and names the catalog photos.
    fs::remove_file(day.join("IN_LR.xmp")).unwrap();
    let p = shotseer::xmp::preview_dir(&day).unwrap();
    assert_eq!((p.create, p.create_in_catalog), (1, 1), "{p:?}");
    // J6-01: the stars and label Lightroom gave HAS_XMP (Shotseer has only its flag) come in first;
    // Shotseer's own reject isn't replaced by Lightroom's neutral pick.
    assert_eq!(p.from_lightroom, 1, "{p:?}");
    let (n, brought, errors) = shotseer::xmp::write_dir(&day).unwrap();
    assert!(errors.is_empty() && n == 1 && brought == 1, "{errors:?}");
    assert_eq!(shotseer::library::load_ratings(&lib).get("2026/2026-11-21/HAS_XMP.ARW"), Some(&3));
    assert_eq!(shotseer::library::load_labels(&lib).get("2026/2026-11-21/HAS_XMP.ARW").map(String::as_str), Some("Red"));
    assert_eq!(shotseer::library::load_flags(&lib).get("2026/2026-11-21/HAS_XMP.ARW").map(String::as_str), Some("reject"));
    assert_eq!(shotseer::xmp::preview_dir(&day).unwrap().from_lightroom, 0, "brought in once");
    assert!(day.join("IN_LR.xmp").exists());

    // "Only for new photos": nothing is created for a catalog photo, and nobody is asked again.
    fs::remove_file(day.join("IN_LR.xmp")).unwrap();
    s.xmp.in_catalog = shotseer::config::InCatalog::New;
    s.save().unwrap();
    shotseer::library::set_rating(&day.join("IN_LR.ARW"), 3).unwrap();
    assert!(!day.join("IN_LR.xmp").exists());
    assert_eq!(told.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(shotseer::xmp::held().is_empty());

    // J6-03: a sidecar that can't be written is reported (the app shows why), the mark is kept.
    let failed = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let f2 = failed.clone();
    shotseer::xmp::on_failed(move |p, why| f2.lock().unwrap().push((p.to_path_buf(), why.to_string())));
    fs::write(day.join("BAD.ARW"), b"not really a photo").unwrap();
    fs::create_dir(day.join("BAD.xmp")).unwrap(); // something in the sidecar's place that isn't a file
    shotseer::library::set_flag(&day.join("BAD.ARW"), Some("pick")).unwrap();
    let got = failed.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, day.join("BAD.ARW"));
    assert_eq!(shotseer::library::load_flags(&lib).get("2026/2026-11-21/BAD.ARW").map(String::as_str), Some("pick"));
}
