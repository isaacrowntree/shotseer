//! The command line's contract with scripts and agents (docs/cli/json.md; J14 in
//! docs/research/jobs/14-cli.md), run as a script would: the real binary, no terminal (stdin is
//! /dev/null, output piped), its own settings file (`SIFTSHOT_CONFIG`), home, catalogs and a
//! synthetic card in a scratch folder. Nothing here touches the user's settings or media.

use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Scratch {
    t: tempfile::TempDir,
}

impl Scratch {
    fn new() -> Scratch {
        let s = Scratch { t: tempfile::tempdir().unwrap() };
        fs::create_dir_all(s.path("home")).unwrap();
        s
    }
    fn path(&self, p: &str) -> PathBuf {
        self.t.path().join(p)
    }
    fn cfg(&self) -> PathBuf {
        self.path("settings.json")
    }
    fn settings(&self, json: &str) {
        fs::write(self.cfg(), json).unwrap();
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_siftshot"));
        c.env("SIFTSHOT_CONFIG", self.cfg())
            .env("SIFTSHOT_CATALOGS", self.path("catalogs"))
            .env("SIFTSHOT_TEST_INSTANCE", "1")
            .env("HOME", self.path("home"))
            .env("SIFTSHOT_LOG", "warn")
            .stdin(Stdio::null());
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().unwrap()
    }
    fn card(&self) -> PathBuf {
        let card = self.path("card");
        siftshot::testkit::Card::new(&card)
            .shot("DSC00001", "2026:11:21 10:00:00", true, "a")
            .shot("DSC00002", "2026:11:21 10:00:05", false, "b")
            .lone_jpeg("DSC00003", "2026:11:21 11:00:00", "c");
        card
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn stdout_json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!("stdout isn't one JSON document ({e}):\n{}\nstderr:\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    })
}

fn stderr_error(o: &Output) -> Value {
    let err = String::from_utf8_lossy(&o.stderr);
    let line = err.lines().rev().find(|l| l.starts_with('{')).unwrap_or_else(|| panic!("no JSON error on stderr:\n{err}"));
    let v: Value = serde_json::from_str(line).unwrap();
    assert_eq!(v["schema"], 1, "{v}");
    assert_eq!(v["error"]["exit"].as_i64(), o.status.code().map(i64::from), "{v}");
    v["error"].clone()
}

fn photos_in(dir: &Path) -> usize {
    walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file() && !e.path().components().any(|c| c.as_os_str() == ".siftshot")).count()
}

/// J14-02: with no terminal, a missing photo library is a usage error (exit 2) saying how to give
/// one; photos are never switched off and nothing is saved.
#[test]
fn unattended_first_import_without_a_library_says_so_and_changes_nothing() {
    let sc = Scratch::new();
    let card = sc.card();
    let o = sc.run(&["import", "--yes", "--json", s(&card)]);
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    let e = stderr_error(&o);
    assert_eq!(e["code"], "no_library");
    assert!(e["hint"].as_str().unwrap().contains("--photos"), "{e}");
    assert!(!sc.cfg().exists(), "no settings were written (photos were never turned off)");
    // Without --json: the same, in words, and still nothing on stdout that looks like a prompt.
    let o = sc.run(&["import", "--yes", s(&card)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&o.stdout).contains("Where should"), "no prompt without a terminal");
    assert!(String::from_utf8_lossy(&o.stderr).contains("No photos library set"), "{}", String::from_utf8_lossy(&o.stderr));
}

/// J14-03: --photos/--videos are this run's, the app's settings stay as they were; --save keeps them.
#[test]
fn photos_given_on_the_command_line_are_not_saved_unless_asked() {
    let sc = Scratch::new();
    let card = sc.card();
    let lib = sc.path("Photos");
    let o = sc.run(&["import", "--yes", "--json", "--photos", s(&lib), s(&card)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = stdout_json(&o);
    assert_eq!((v["schema"].as_i64(), v["command"].as_str()), (Some(1), Some("import")));
    assert_eq!(v["saved_settings"], false);
    assert!(v["result"]["copied"].as_u64().unwrap() >= 3, "{v}");
    assert!(photos_in(&lib) >= 3);
    assert!(!sc.cfg().exists(), "the app's settings weren't touched");
    // J14-11: a script's output has no progress redraws.
    assert!(!o.stderr.contains(&b'\r') && !o.stdout.contains(&b'\r'));

    let lib2 = sc.path("Photos2");
    let o = sc.run(&["import", "--yes", "--save", "--photos", s(&lib2), s(&card)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let saved: Value = serde_json::from_slice(&fs::read(sc.cfg()).unwrap()).unwrap();
    assert_eq!(saved["photos"]["dest"].as_str(), Some(s(&lib2)), "--save keeps it");
}

/// J14-04: declining, or a confirmation nobody can answer, is exit 4 and changes nothing; a dry
/// run is a complete JSON plan.
#[test]
fn a_confirmation_without_a_terminal_refuses_and_a_dry_run_is_the_whole_plan() {
    let sc = Scratch::new();
    let card = sc.card();
    let lib = sc.path("Photos");
    sc.settings(&format!(r#"{{"photos": {{"dest": {:?}, "enabled": true}}, "confirm": true}}"#, s(&lib)));
    let o = sc.run(&["import", "--json", s(&card)]);
    assert_eq!(o.status.code(), Some(4), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stderr_error(&o)["code"], "needs_confirmation");
    assert_eq!(photos_in(&lib), 0, "nothing imported");

    let o = sc.run(&["import", "--dry-run", "--json", s(&card)]);
    assert!(o.status.success());
    let v = stdout_json(&o);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["copies"].as_array().unwrap().len(), v["streams"][0]["new_files"].as_u64().unwrap() as usize, "every copy listed, not 20");
    assert!(v.get("result").is_none());
    assert_eq!(photos_in(&lib), 0);
}

/// J14-04: usage errors are exit 2 (JSON under --json); a bare `siftshot` prints help, not an
/// endless card wait (J14-09); bad enum values are refused, not silently treated as "ask" (J14-13).
#[test]
fn usage_errors_exit_2() {
    let sc = Scratch::new();
    let o = sc.run(&["import", "--frobnicate", "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr_error(&o)["code"], "usage");
    let o = sc.run(&[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Usage:"));
    let o = sc.run(&["sync", "push", "--then", "Fre"]);
    assert_eq!(o.status.code(), Some(2), "a typo in --then is an error");
    let o = sc.run(&["stats", "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr_error(&o)["code"], "no_library");
    // The help documents the exit codes and the environment.
    let o = sc.run(&["--help"]);
    let help = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success() && help.contains("EXIT STATUS") && help.contains("SIFTSHOT_CONFIG") && help.contains("needs_confirmation"), "{help}");
}

/// J14-04: `xmp` with a sidecar it couldn't write exits 1 (partly_failed), its JSON naming the photo.
#[cfg(unix)]
#[test]
fn a_failed_sidecar_is_exit_1() {
    use std::os::unix::fs::PermissionsExt;
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    let day = lib.join("2026/2026-11-21");
    fs::create_dir_all(lib.join(".siftshot")).unwrap();
    fs::create_dir_all(&day).unwrap();
    fs::write(day.join("DSC1.ARW"), b"raw").unwrap();
    fs::write(lib.join(".siftshot/flags.json"), r#"{"2026/2026-11-21/DSC1.ARW": "pick"}"#).unwrap();
    fs::set_permissions(&day, fs::Permissions::from_mode(0o555)).unwrap();
    let o = sc.run(&["xmp", "--json", s(&lib)]);
    fs::set_permissions(&day, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stderr_error(&o)["code"], "partly_failed");
    let v = stdout_json(&o);
    assert!(v["failed"][0]["photo"].as_str().unwrap().ends_with("DSC1.ARW"), "{v}");
    // Writable again: it works, exit 0.
    let o = sc.run(&["xmp", "--json", s(&lib)]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stdout_json(&o)["created"], 1);
}

/// J14-12: secrets are never printed: `config` hides the camera password and sync keys, and
/// `tether` without a terminal (and always under --json) doesn't show the password.
#[test]
fn secrets_are_never_printed() {
    let sc = Scratch::new();
    let lib = sc.path("Photos");
    fs::create_dir_all(lib.join(".siftshot")).unwrap();
    sc.settings(&format!(
        r#"{{"photos": {{"dest": {:?}}}, "tether": {{"password": "hunter2-camera"}},
            "sync": {{"peers": [{{"id": "x", "name": "Main", "token": "sekrit-token", "addr": null}}]}}}}"#,
        s(&lib)
    ));
    for args in [&["config"][..], &["config", "--json"]] {
        let o = sc.run(args);
        let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success() && !all.contains("hunter2") && !all.contains("sekrit") && all.contains("(hidden)"), "{all}");
    }
    for json in [false, true] {
        let mut c = sc.cmd();
        c.args(["tether", "--no-usb", "--port", "0"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        if json {
            c.arg("--json");
        }
        let mut child = c.spawn().unwrap();
        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        // Read until the camera instructions (human) or the first event (JSON) are out, then stop it.
        let (tx, rx) = std::sync::mpsc::channel();
        for stream in [Box::new(out) as Box<dyn std::io::Read + Send>, Box::new(err)] {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(stream).lines().map_while(Result::ok) {
                    let _ = tx.send(l);
                }
            });
        }
        let mut seen = String::new();
        while let Ok(l) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
            seen += &l;
            seen.push('\n');
            if l.contains("Password") || l.contains("\"ready\"") {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        assert!(seen.contains("Password") || seen.contains("\"ready\""), "{seen}");
        assert!(!seen.contains("hunter2"), "json={json}: {seen}");
    }
}
