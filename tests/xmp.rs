//! Lightroom sidecars end to end: write-through from set_flag / save_edit, and `shotseer xmp`
//! (its dry run changes nothing; a real run writes; a second run has nothing left to do).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| (e.path().display().to_string(), fs::read(e.path()).unwrap()))
        .collect()
}

#[test]
fn write_through_and_the_cli_refresh() {
    let t = tempfile::tempdir().unwrap();
    // This process (and the CLI it runs) use a throwaway settings file: sidecars on by default.
    // SAFETY: this test binary's only test that sets it, before the CLI it starts or any thread reads it.
    unsafe { std::env::set_var("SHOTSEER_CONFIG", t.path().join("settings.json")) };
    let lib = t.path().join("Photos");
    let day = lib.join("2026/2026-11-21");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    fs::create_dir_all(&day).unwrap();
    for f in ["DSC1.ARW", "DSC2.ARW", "DSC2.JPG", "IMG3.HEIC"] {
        fs::write(day.join(f), b"not really a photo").unwrap();
    }
    fs::write(day.join("DSC2.xmp"), include_str!("fixtures/xmp/lightroom-arw.xmp").replace("DSC00611", "DSC2")).unwrap();

    // Write-through: a flag set in shotseer lands in the sidecar straight away.
    shotseer::library::set_flag(&day.join("DSC1.ARW"), Some("pick")).unwrap();
    let s1 = fs::read_to_string(day.join("DSC1.xmp")).unwrap();
    assert!(s1.contains("xmpDM:pick=\"1\""), "{s1}");
    // Stars and colour labels too (stored with the library, keyed like flags).
    shotseer::library::set_rating(&day.join("DSC1.ARW"), 4).unwrap();
    shotseer::library::set_label(&day.join("DSC1.ARW"), Some("yellow")).unwrap();
    let s1 = fs::read_to_string(day.join("DSC1.xmp")).unwrap();
    assert!(s1.contains("xmp:Rating=\"4\"") && s1.contains("xmp:Label=\"Yellow\""), "{s1}");
    assert!(
        shotseer::library::set_rating(&day.join("DSC1.ARW"), 6).is_err()
            && shotseer::library::set_label(&day.join("DSC1.ARW"), Some("Pink")).is_err()
    );
    shotseer::library::set_label(&day.join("DSC1.ARW"), None).unwrap();
    assert!(!fs::read_to_string(day.join("DSC1.xmp")).unwrap().contains("xmp:Label"));
    assert_eq!(shotseer::library::load_ratings(&lib).get("2026/2026-11-21/DSC1.ARW"), Some(&4));
    assert!(shotseer::library::load_labels(&lib).is_empty());
    shotseer::develop::save_edit(&day.join("DSC1.ARW"), &shotseer::develop::Edit { exposure: 0.3, ..Default::default() }).unwrap();
    assert!(fs::read_to_string(day.join("DSC1.xmp")).unwrap().contains("crs:Exposure2012=\"+0.30\""));
    // A HEIC can't take a sidecar: the flag is saved, nothing else is written.
    shotseer::library::set_flag(&day.join("IMG3.HEIC"), Some("reject")).unwrap();
    assert!(!day.join("IMG3.xmp").exists());

    // Flags written behind shotseer's back (as an older version or sync would leave them).
    fs::write(
        lib.join(".shotseer/flags.json"),
        r#"{"2026/2026-11-21/DSC1.ARW": "pick", "2026/2026-11-21/DSC2.ARW": "reject", "2026/2026-11-21/IMG3.HEIC": "reject"}"#,
    )
    .unwrap();
    let cli = env!("CARGO_BIN_EXE_shotseer");
    let before = snapshot(t.path());
    let o = Command::new(cli).args(["xmp", "--dry-run"]).arg(&lib).output().unwrap();
    // Paths are printed the system's way: backslashes on Windows.
    let out = String::from_utf8_lossy(&o.stdout).replace('\\', "/");
    assert!(o.status.success(), "{out}{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("update  2026/2026-11-21/DSC2.xmp  (flag reject)") && out.contains("skip    2026/2026-11-21/IMG3.HEIC"), "{out}");
    assert_eq!(snapshot(t.path()), before, "the dry run wrote nothing");

    let o = Command::new(cli).arg("xmp").arg(&lib).output().unwrap();
    assert!(o.status.success());
    let s2 = fs::read_to_string(day.join("DSC2.xmp")).unwrap();
    assert!(s2.contains("xmpDM:pick=\"-1\"") && s2.contains("exif:GPSLatitude=\"33,51.5310S\""), "{s2}");
    let o = Command::new(cli).arg("xmp").arg(&lib).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("0 sidecars created, 0 updated"), "second run has nothing to do");

    // J5-02: an edit made on a RAW+JPEG pair (the editor shows the JPEG) belongs to the shot: it's
    // kept under the RAW and reaches the RAW's sidecar, which is what Lightroom reads.
    use shotseer::develop::{Edit, edit_for, load_edits, save_edit};
    // An edit saved under the JPEG before keys followed the shot is still found, then moved.
    fs::write(lib.join(".shotseer/edits.json"), r#"{"2026/2026-11-21/DSC2.JPG": {"exposure": 0.2}}"#).unwrap();
    assert_eq!(edit_for(&day.join("DSC2.ARW")).exposure, 0.2, "an old JPEG-keyed edit is the shot's edit");
    save_edit(&day.join("DSC2.JPG"), &Edit { exposure: 0.7, ..Default::default() }).unwrap();
    let edits = load_edits(&lib);
    assert_eq!(edits.keys().collect::<Vec<_>>(), ["2026/2026-11-21/DSC2.ARW"], "kept under the RAW, the JPEG key moved");
    assert_eq!((edit_for(&day.join("DSC2.JPG")).exposure, edit_for(&day.join("DSC2.ARW")).exposure), (0.7, 0.7));
    let s2 = fs::read_to_string(day.join("DSC2.xmp")).unwrap();
    assert!(s2.contains("crs:Exposure2012=\"+0.70\""), "the RAW's sidecar has the edit: {s2}");
}
