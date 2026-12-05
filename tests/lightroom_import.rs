//! `shotseer lightroom import` against a catalog built here from Lightroom Classic's schema (the
//! tables and columns `shotseer::lightroom::import` reads; see its module notes for the sources).
//! Never the owner's catalog: everything is in a scratch folder, and the CLI runs with its own
//! settings file.

use rusqlite::{Connection, params};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SCHEMA: &str = "
CREATE TABLE Adobe_variablesTable (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, name, type, value NOT NULL DEFAULT '');
CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, absolutePath UNIQUE NOT NULL DEFAULT '', name NOT NULL DEFAULT '', relativePathFromCatalog);
CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, parentId INTEGER, pathFromRoot NOT NULL DEFAULT '', rootFolder INTEGER NOT NULL DEFAULT 0, visibility INTEGER);
CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, baseName NOT NULL DEFAULT '', errorMessage, errorTime, extension NOT NULL DEFAULT '', externalModTime, folder INTEGER NOT NULL DEFAULT 0, idx_filename NOT NULL DEFAULT '', importHash, lc_idx_filename NOT NULL DEFAULT '', lc_idx_filenameExtension NOT NULL DEFAULT '', md5, modTime, originalFilename NOT NULL DEFAULT '', sidecarExtensions);
CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, aspectRatioCache NOT NULL DEFAULT -1, bitDepth NOT NULL DEFAULT 0, captureTime, colorChannels NOT NULL DEFAULT 0, colorLabels NOT NULL DEFAULT '', colorMode NOT NULL DEFAULT -1, copyCreationTime NOT NULL DEFAULT -63113817600, copyName, copyReason, developSettingsIDCache, fileFormat NOT NULL DEFAULT 'unset', fileHeight, fileWidth, hasMissingSidecars, masterImage INTEGER, orientation, originalCaptureTime, originalRootEntity INTEGER, panningDistanceH, panningDistanceV, pick NOT NULL DEFAULT 0, positionInFolder NOT NULL DEFAULT 'z', propertiesCache, pyramidIDCache, rating, rootFile INTEGER NOT NULL DEFAULT 0, sidecarStatus, touchCount NOT NULL DEFAULT 0, touchTime NOT NULL DEFAULT 0);
CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, id_global UNIQUE NOT NULL, dateCreated NOT NULL DEFAULT '', genealogy NOT NULL DEFAULT '', imageCountCache DEFAULT -1, includeOnExport INTEGER NOT NULL DEFAULT 1, includeParents INTEGER NOT NULL DEFAULT 1, includeSynonyms INTEGER NOT NULL DEFAULT 1, keywordType, lastApplied, lc_name, name, parent INTEGER);
CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image INTEGER NOT NULL DEFAULT 0, tag INTEGER NOT NULL DEFAULT 0);
CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId NOT NULL DEFAULT '', genealogy NOT NULL DEFAULT '', imageCount, name NOT NULL DEFAULT '', parent INTEGER, systemOnly NOT NULL DEFAULT '');
CREATE TABLE AgLibraryCollectionImage (id_local INTEGER PRIMARY KEY, collection INTEGER NOT NULL DEFAULT 0, image INTEGER NOT NULL DEFAULT 0, isSelected NOT NULL DEFAULT 0, pick NOT NULL DEFAULT 0, positionInCollection);
CREATE TABLE AgLibraryIPTC (id_local INTEGER PRIMARY KEY, altTextAccessibility, caption, copyright, extDescrAccessibility, image INTEGER NOT NULL DEFAULT 0);
CREATE TABLE AgHarvestedIptcMetadata (id_local INTEGER PRIMARY KEY, image INTEGER, cityRef INTEGER, copyrightState INTEGER, countryRef INTEGER, creatorRef INTEGER, isoCountryCodeRef INTEGER, jobIdentifierRef INTEGER, locationDataOrigination NOT NULL DEFAULT 'unset', locationGPSSequence NOT NULL DEFAULT -1, locationRef INTEGER, stateRef INTEGER);
CREATE TABLE AgInternedIptcCity (id_local INTEGER PRIMARY KEY, searchIndex, value);
CREATE TABLE AgInternedIptcState (id_local INTEGER PRIMARY KEY, searchIndex, value);
CREATE TABLE AgInternedIptcCountry (id_local INTEGER PRIMARY KEY, searchIndex, value);
CREATE TABLE AgInternedIptcLocation (id_local INTEGER PRIMARY KEY, searchIndex, value);
CREATE TABLE AgInternedIptcCreator (id_local INTEGER PRIMARY KEY, searchIndex, value);
";

/// Lightroom's `touchTime` (seconds since 2001-01-01) for a unix time in ms.
fn cocoa(ms: i64) -> f64 {
    ms as f64 / 1000.0 - 978_307_200.0
}

const DAY: &str = "2025/2025-06-06";

/// A catalog made on another computer: its photos under `D:/Photos/Library/`, the same day folder
/// the library has. DSC1 picked, 3 stars, Red, keyword Places › Sydney, caption, city; DSC2 rejected,
/// 5 stars; DSC3 4 stars with a custom label; DSC4 (a JPEG) untouched; DSC9 isn't in the library;
/// a virtual copy of DSC1; collections: Weddings › Best (static: DSC1, DSC3, DSC9), a smart one, the
/// Quick Collection.
fn catalog(path: &Path, touched_ms: i64) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(SCHEMA).unwrap();
    c.execute(
        "INSERT INTO Adobe_variablesTable VALUES (1, 'v1', 'Adobe_storeProviderID', NULL, 'A1B2C3D4-0000-1111-2222-333344445555')",
        [],
    )
    .unwrap();
    c.execute("INSERT INTO AgLibraryRootFolder VALUES (10, 'r', 'D:/Photos/Library/', 'Library', NULL)", []).unwrap();
    c.execute("INSERT INTO AgLibraryFolder VALUES (20, 'f0', NULL, '', 10, NULL)", []).unwrap();
    c.execute(&format!("INSERT INTO AgLibraryFolder VALUES (21, 'f1', NULL, '{DAY}/', 10, NULL)"), []).unwrap();
    let t = cocoa(touched_ms);
    // (image id, file name, pick, rating, label)
    let photos: [(i64, &str, f64, Option<f64>, &str); 5] = [
        (101, "DSC1.ARW", 1.0, Some(3.0), "Red"),
        (102, "DSC2.ARW", -1.0, Some(5.0), ""),
        (103, "DSC3.ARW", 0.0, Some(4.0), "Custom"),
        (104, "DSC4.JPG", 0.0, None, ""),
        (109, "DSC9.ARW", 1.0, None, ""),
    ];
    for (id, name, pick, rating, label) in photos {
        let (base, ext) = name.split_once('.').unwrap();
        c.execute(
            "INSERT INTO AgLibraryFile (id_local, id_global, baseName, extension, folder, idx_filename, lc_idx_filename, lc_idx_filenameExtension, originalFilename) VALUES (?1, ?2, ?3, ?4, 21, ?5, lower(?5), lower(?4), ?5)",
            params![id + 1000, format!("file{id}"), base, ext, name],
        )
        .unwrap();
        c.execute(
            "INSERT INTO Adobe_images (id_local, id_global, captureTime, colorLabels, fileFormat, pick, rating, rootFile, touchTime) VALUES (?1, ?2, '2025-06-06T10:00:00', ?3, 'RAW', ?4, ?5, ?6, ?7)",
            params![id, format!("img{id}"), label, pick, rating, id + 1000, t],
        )
        .unwrap();
    }
    // A virtual copy of DSC1: same file, its own (rejected) flag. Left out.
    c.execute("INSERT INTO Adobe_images (id_local, id_global, copyName, masterImage, pick, rootFile, touchTime) VALUES (199, 'vc', 'Copy 1', 101, -1, 1101, ?1)", [t]).unwrap();
    // Keywords: the unnamed root, Places › Sydney.
    c.execute("INSERT INTO AgLibraryKeyword (id_local, id_global, genealogy, name, parent) VALUES (300, 'k0', '', NULL, NULL)", [])
        .unwrap();
    c.execute("INSERT INTO AgLibraryKeyword (id_local, id_global, genealogy, name, lc_name, parent) VALUES (301, 'k1', '/6300/6301', 'Places', 'places', 300)", []).unwrap();
    c.execute("INSERT INTO AgLibraryKeyword (id_local, id_global, genealogy, name, lc_name, parent) VALUES (302, 'k2', '/6300/6301/6302', 'Sydney', 'sydney', 301)", []).unwrap();
    c.execute("INSERT INTO AgLibraryKeywordImage (image, tag) VALUES (101, 302)", []).unwrap();
    c.execute("INSERT INTO AgLibraryIPTC (image, caption, copyright) VALUES (101, 'Bondi at dawn', '© Someone')", []).unwrap();
    c.execute("INSERT INTO AgInternedIptcCity (id_local, value) VALUES (400, 'Sydney')", []).unwrap();
    c.execute("INSERT INTO AgInternedIptcCountry (id_local, value) VALUES (401, 'Australia')", []).unwrap();
    c.execute("INSERT INTO AgHarvestedIptcMetadata (image, cityRef, countryRef) VALUES (101, 400, 401)", []).unwrap();
    // Collections.
    c.execute("INSERT INTO AgLibraryCollection VALUES (500, 'com.adobe.ag.library.group', '', NULL, 'Weddings', NULL, '')", []).unwrap();
    c.execute("INSERT INTO AgLibraryCollection VALUES (501, 'com.adobe.ag.library.collection', '', NULL, 'Best', 500, '')", []).unwrap();
    c.execute(
        "INSERT INTO AgLibraryCollection VALUES (502, 'com.adobe.ag.library.smart_collection', '', NULL, 'Five stars', NULL, '')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO AgLibraryCollection VALUES (503, 'com.adobe.ag.library.collection', '', NULL, 'Quick Collection', NULL, 1.0)",
        [],
    )
    .unwrap();
    for (pos, image) in [(1, 103), (2, 101), (3, 109)] {
        c.execute(
            "INSERT INTO AgLibraryCollectionImage (collection, image, positionInCollection) VALUES (501, ?1, ?2)",
            params![image, pos.to_string()],
        )
        .unwrap();
    }
    c.execute("INSERT INTO AgLibraryCollectionImage (collection, image, positionInCollection) VALUES (503, 104, '1')", []).unwrap();
}

struct Setup {
    t: tempfile::TempDir,
    lib: PathBuf,
    lrcat: PathBuf,
}

fn setup() -> Setup {
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("Photos");
    let day = lib.join(DAY);
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    fs::create_dir_all(&day).unwrap();
    for f in ["DSC1.ARW", "DSC2.ARW", "DSC3.ARW", "DSC4.JPG"] {
        fs::write(day.join(f), format!("not really {f}")).unwrap();
    }
    fs::create_dir_all(t.path().join("home")).unwrap();
    let lrcat = t.path().join("Lightroom/Lightroom Catalog.lrcat");
    fs::create_dir_all(lrcat.parent().unwrap()).unwrap();
    Setup { t, lib, lrcat }
}

impl Setup {
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_shotseer"))
            .args(args)
            .env("SHOTSEER_CONFIG", self.t.path().join("settings.json"))
            .env("SHOTSEER_CATALOGS", self.t.path().join("catalogs"))
            .env("SHOTSEER_TEST_INSTANCE", "1")
            .env("HOME", self.t.path().join("home"))
            .env("SHOTSEER_LOG", "warn")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
    fn import(&self, extra: &[&str]) -> (Output, Value) {
        let mut args = vec!["lightroom", "import", self.lrcat.to_str().unwrap(), "--into", self.lib.to_str().unwrap(), "--json"];
        args.extend_from_slice(extra);
        let o = self.run(&args);
        let v = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
        (o, v)
    }
}

fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| (e.path().display().to_string(), fs::read(e.path()).unwrap()))
        .collect();
    v.sort();
    v
}

fn has(list: &Value, photo: &str, kind: &str) -> bool {
    list.as_array().unwrap().iter().any(|c| c["photo"] == format!("{DAY}/{photo}") && c["kind"] == kind)
}

#[test]
fn a_catalog_from_another_computer_comes_in_and_shotseers_newer_marks_stay() {
    let s = setup();
    let lr_touch = shotseer::records::now_ms() - 3_600_000; // Lightroom's last change: an hour ago
    catalog(&s.lrcat, lr_touch);
    // Shotseer flagged DSC2 a pick after that: it stays.
    // (Written directly: the library's setters would read this process's settings, not a scratch file.)
    fs::write(s.lib.join(".shotseer/flags.json"), format!(r#"{{"{DAY}/DSC2.ARW": "pick"}}"#)).unwrap();
    shotseer::records::touch_at_for_tests(&s.lib, &format!("{DAY}/DSC2.ARW"), "flags.json", shotseer::records::now_ms()).unwrap();
    let lib_before = snapshot(&s.lib);
    let cat_before = fs::read(&s.lrcat).unwrap();

    // Dry run: the whole plan, nothing changed.
    let (o, v) = s.import(&["--dry-run"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!((v["schema"].as_i64(), v["command"].as_str(), v["dry_run"].as_bool()), (Some(1), Some("lightroom import"), Some(true)));
    assert_eq!(v["photos"], 5, "virtual copies aside: {v}");
    assert_eq!(v["matched"], 4);
    assert_eq!(v["virtual_copies"], 1);
    assert_eq!(v["not_in_library"], serde_json::json!([format!("D:/Photos/Library/{DAY}/DSC9.ARW")]));
    assert_eq!(v["folders"][0]["lightroom"], format!("D:/Photos/Library/{DAY}/"));
    assert_eq!(v["folders"][0]["library"], DAY, "found by its folders, not its drive");
    for (photo, kind) in [
        ("DSC1.ARW", "flag"),
        ("DSC1.ARW", "stars"),
        ("DSC1.ARW", "label"),
        ("DSC1.ARW", "keywords"),
        ("DSC1.ARW", "iptc"),
        ("DSC2.ARW", "stars"),
        ("DSC3.ARW", "stars"),
    ] {
        assert!(has(&v["changes"], photo, kind), "{photo} {kind}: {}", v["changes"]);
    }
    assert!(has(&v["kept"], "DSC2.ARW", "flag"), "Shotseer's newer pick stays: {}", v["kept"]);
    assert!(!has(&v["changes"], "DSC2.ARW", "flag"));
    assert!(!has(&v["changes"], "DSC4.JPG", "flag"), "an unflagged photo in Lightroom leaves Shotseer's flag alone");
    assert_eq!(v["unknown_labels"], serde_json::json!(["Custom"]));
    let cols = v["collections"].as_array().unwrap();
    let best = cols.iter().find(|c| c["name"] == "Weddings / Best").expect("the static collection, with its set");
    assert_eq!((best["action"].as_str(), best["photos"].as_u64(), best["missing"].as_u64()), (Some("new"), Some(2), Some(1)));
    assert_eq!(cols.iter().find(|c| c["name"] == "Five stars").unwrap()["action"], "skipped");
    assert!(!cols.iter().any(|c| c["name"] == "Quick Collection"), "system collections stay in Lightroom");
    assert_eq!(snapshot(&s.lib), lib_before, "the dry run changed nothing");

    // Without --yes and no terminal: refused, nothing changed.
    let (o, _) = s.import(&[]);
    assert_eq!(o.status.code(), Some(4), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(snapshot(&s.lib), lib_before);

    // The real run.
    let (o, v) = s.import(&["--yes"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(v["dry_run"], false);
    let rel = |f: &str| format!("{DAY}/{f}");
    let flags = shotseer::library::load_flags(&s.lib);
    assert_eq!(flags.get(&rel("DSC1.ARW")).map(String::as_str), Some("pick"));
    assert_eq!(flags.get(&rel("DSC2.ARW")).map(String::as_str), Some("pick"), "kept: Shotseer's was newer");
    assert_eq!(flags.get(&rel("DSC4.JPG")), None);
    let stars = shotseer::library::load_ratings(&s.lib);
    assert_eq!((stars.get(&rel("DSC1.ARW")), stars.get(&rel("DSC2.ARW")), stars.get(&rel("DSC3.ARW"))), (Some(&3), Some(&5), Some(&4)));
    assert_eq!(shotseer::library::load_labels(&s.lib).get(&rel("DSC1.ARW")).map(String::as_str), Some("Red"));
    assert_eq!(shotseer::library::load_keywords(&s.lib).get(&rel("DSC1.ARW")), Some(&vec!["Places|Sydney".to_string()]));
    let iptc = shotseer::library::load_iptc(&s.lib).remove(&rel("DSC1.ARW")).unwrap();
    assert_eq!(
        (iptc.caption.as_deref(), iptc.copyright.as_deref(), iptc.city.as_deref(), iptc.country.as_deref()),
        (Some("Bondi at dawn"), Some("© Someone"), Some("Sydney"), Some("Australia"))
    );
    // The values carry Lightroom's change time, so sync and a later import compare correctly.
    assert_eq!(shotseer::records::changed(&s.lib)[&rel("DSC1.ARW")]["flags.json"] / 1000, lr_touch / 1000);
    // The collection is a hand-picked Shotseer collection, in Lightroom's order.
    let c = shotseer::collections::load(&s.lib).into_iter().find(|c| c.name == "Weddings / Best").expect("collection saved");
    let id = c.query.list.clone().expect("a hand-picked list");
    assert_eq!(shotseer::collections::load_lists(&s.lib)[&id], vec![rel("DSC3.ARW"), rel("DSC1.ARW")]);
    let o = s.run(&["collections", "show", "Weddings / Best", "--library", s.lib.to_str().unwrap(), "--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let shown: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(shown["photos"], 2, "{shown}");
    // Nothing moved or copied; the catalog is exactly as it was.
    assert_eq!(fs::read(&s.lrcat).unwrap(), cat_before, "the catalog is never written");
    for f in ["DSC1.ARW", "DSC2.ARW", "DSC3.ARW", "DSC4.JPG"] {
        assert_eq!(fs::read(s.lib.join(DAY).join(f)).unwrap(), format!("not really {f}").into_bytes());
    }
    assert!(!s.lib.join(DAY).join("DSC9.ARW").exists());

    // Again: nothing new, the collection is the same.
    let (o, v) = s.import(&["--yes"]);
    assert!(o.status.success());
    assert_eq!(v["changes"], serde_json::json!([]), "{v}");
    assert_eq!(v["collections"].as_array().unwrap().iter().find(|c| c["name"] == "Weddings / Best").unwrap()["action"], "same");
}

/// While Lightroom has the catalog open it reads a copy (the last committed state), never the
/// catalog itself, and leaves no copy behind.
#[test]
fn an_open_catalog_is_read_from_a_copy_and_never_touched() {
    let s = setup();
    catalog(&s.lrcat, shotseer::records::now_ms());
    let mut lock = s.lrcat.as_os_str().to_owned();
    lock.push(".lock");
    fs::write(&lock, b"Lightroom").unwrap();
    let before = snapshot(s.lrcat.parent().unwrap());
    let tmp_before = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("shotseer-lrcat-"))
        .count();
    let (o, v) = s.import(&["--dry-run"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(v["read_a_copy"], true);
    assert_eq!(v["matched"], 4);
    assert_eq!(snapshot(s.lrcat.parent().unwrap()), before, "catalog, lock and folder untouched");
    let tmp_after = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("shotseer-lrcat-"))
        .count();
    assert!(tmp_after <= tmp_before, "the private copy is removed");
}

/// Not a catalog, or not there: a clear error with a stable code, nothing changed.
#[test]
fn a_missing_or_foreign_file_is_an_error() {
    let s = setup();
    let (o, _) = s.import(&["--dry-run"]);
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("\"not_found\""), "{err}");
    fs::write(&s.lrcat, b"").unwrap();
    Connection::open(&s.lrcat).unwrap().execute_batch("CREATE TABLE x (a)").unwrap();
    let (o, _) = s.import(&["--dry-run"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("doesn't look like a Lightroom Classic catalog"));
}
