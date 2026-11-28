//! Stream E's CLI: the agent route for culling (`stack`, `unstack`, `clocks`, `coverage --json`,
//! `profile --json`) on a scratch library. HOME and the settings file point into the scratch folder,
//! so nothing reads or writes the user's own caches or settings.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests: a panic is how a test fails")]

use serde_json::Value;
use siftshot::testkit::{Exif, burst_frame, photo_in, picture};
use std::path::Path;
use std::process::Command;

/// Whether it succeeded, and stdout (the JSON document under --json; messages go to stderr then),
/// with stderr after it when it failed.
fn cli(home: &Path, args: &[&str]) -> (bool, String) {
    let (code, stdout, stderr) = cli_code(home, args);
    (code == Some(0), if code == Some(0) { stdout } else { stdout + &stderr })
}

/// The exit status, stdout and stderr.
fn cli_code(home: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_siftshot"))
        .args(args)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("LOCALAPPDATA", home.join("local"))
        .env("SIFTSHOT_CONFIG", home.join("settings.json"))
        .env("SIFTSHOT_FACES", "off")
        .env("SIFTSHOT_LOG", "off")
        .output()
        .unwrap();
    (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn the_cull_cli_stacks_lines_up_clocks_checks_coverage_and_shows_the_profile() {
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("Photos");
    siftshot::library::library_id(&lib).unwrap();
    let day = lib.join("2026/2026-11-08");
    for (i, ms) in [0u32, 200, 400].iter().enumerate() {
        photo_in(&day, &format!("BUR{i}"), &burst_frame(5, 640, 427, ms / 50, 0.0), &Exif::at("2026:11:08 14:00:00").ms(*ms));
    }
    photo_in(&day, "A1", &picture(6, 640, 427), &Exif::at("2026:11:08 15:00:00").body("ILCE-7M5", "1"));
    photo_in(&day, "B1", &picture(7, 640, 427), &Exif::at("2026:11:08 14:59:00").body("ILCE-7M4", "2"));
    let p = |n: &str| day.join(format!("{n}.ARW")).display().to_string();
    let stack_of =
        |n: &str| siftshot::browse::shots_in(&day).into_iter().find(|s| s.name == n).and_then(|s| s.stack).map(|s| (s.id, s.kind, s.size));

    // A burst by shot times; unstack one frame, stack two photos by hand.
    assert_eq!(stack_of("BUR0").map(|s| s.2), Some(3));
    let (ok, out) = cli(t.path(), &["unstack", &p("BUR2"), "--dry-run", "--json"]);
    assert!(ok, "{out}");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["dry_run"], true);
    assert_eq!(stack_of("BUR0").map(|s| s.2), Some(3), "a dry run changes nothing");
    let (ok, out) = cli(t.path(), &["unstack", &p("BUR2")]);
    assert!(ok, "{out}");
    assert_eq!(stack_of("BUR0").map(|s| s.2), Some(2));
    assert_eq!(stack_of("BUR2"), None);
    let (ok, out) = cli(t.path(), &["stack", &p("A1"), &p("B1"), "--top", &p("B1")]);
    assert!(ok, "{out}");
    assert_eq!(stack_of("A1").map(|s| (s.1, s.2)), Some((siftshot::stacks::Kind::Manual, 2)));

    // Line B's clock up with A's from one moment both saw.
    let (ok, out) = cli(t.path(), &["clocks", "match", &p("A1"), &p("B1"), "--json"]);
    assert!(ok, "{out}");
    let l: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((l["body"].as_str(), l["offset_ms"].as_f64()), (Some("SONY ILCE-7M4 #2"), Some(60_000.0)));
    let (ok, out) = cli(t.path(), &["clocks", "list", "--library", &lib.display().to_string(), "--json"]);
    assert!(ok, "{out}");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["offsets"]["SONY ILCE-7M4 #2"], 60_000);
    // Forgetting them asks, and without a terminal refuses (exit 4) unless given --yes.
    let (code, _, err) = cli_code(t.path(), &["clocks", "reset", "--library", &lib.display().to_string(), "--json"]);
    assert_eq!(code, Some(4), "{err}");
    assert!(err.contains("needs_confirmation"), "{err}");
    assert_eq!(siftshot::timeline::load(&lib).len(), 2, "refused: nothing forgotten");

    // A coverage list, kept for the day; nobody's known to People in this library.
    let d = day.display().to_string();
    let (ok, out) = cli(t.path(), &["coverage", &d, "--names", "Ann, Ben", "--save", "--json"]);
    assert!(ok, "{out}");
    let c: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        c["people"].as_array().unwrap().iter().map(|x| (x["name"].as_str().unwrap(), x["status"].as_str().unwrap())).collect::<Vec<_>>(),
        [("Ann", "unknown"), ("Ben", "unknown")]
    );
    assert_eq!(siftshot::coverage::list(&lib, &day), ["Ann", "Ben"]);
    let (ok, out) = cli(t.path(), &["coverage", &d, "--json"]);
    assert!(ok && out.contains("\"Ben\""), "the saved list: {out}");

    // The profile is a file; nothing learned yet.
    let (ok, out) = cli(t.path(), &["profile", "show", "--library", &lib.display().to_string(), "--json"]);
    assert!(ok, "{out}");
    let i: Value = serde_json::from_str(&out).unwrap();
    assert!(i["path"].as_str().unwrap().ends_with("taste.json") && i["learned"] == false && i["learning"] == true, "{i}");
}
